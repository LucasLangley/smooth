//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// How many apps offer something to play.
    pub sources: usize,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_seek, self.sources)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev, o.can_seek, o.sources)
            // The words of a song are shown by this moment: more than this off is seen.
            && (self.now() - o.now()).abs() < 0.25
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Sessions came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the next app that has something to play.
    Other,
    Players,
    Preview(u64, Button),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

/// What Windows says about one player, as plain values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    playing: bool,
    can_toggle: bool,
    can_play: bool,
    can_pause: bool,
    can_next: bool,
    can_prev: bool,
    can_seek: bool,
    /// Seconds.
    length: f64,
    position: f64,
    /// Seconds since 1601, when `position` was true.
    stamp: f64,
}
impl Seen {
    /// Windows swaps the objects behind these answers on a thread of its own, without a lock: asked at that very moment, it hands
    /// out one that is already freed, and the whole program falls (0xC0000374). It tells of a change from that same thread, one at
    /// a time for each session, and waits for us there. So ask only from inside its events, where nothing can be swapped.
    fn ask(s: &Session) -> Result<Self> {
        let i = s.GetPlaybackInfo()?;
        let c = i.Controls()?;
        // The buttons work without a timeline.
        let (start, end, position, stamp) = s
            .GetTimelineProperties()
            .and_then(|t| Ok((t.StartTime()?.Duration, t.EndTime()?.Duration, t.Position()?.Duration, t.LastUpdatedTime()?.UniversalTime)))
            .unwrap_or_default();
        Ok(Self {
            playing: i.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
            can_toggle: c.IsPlayPauseToggleEnabled()?,
            can_play: c.IsPlayEnabled()?,
            can_pause: c.IsPauseEnabled()?,
            can_next: c.IsNextEnabled()?,
            can_prev: c.IsPreviousEnabled()?,
            can_seek: c.IsPlaybackPositionEnabled()?,
            length: end as f64 / TICKS - start as f64 / TICKS,
            position: position as f64 / TICKS,
            stamp: stamp as f64 / TICKS,
        })
    }
    /// The position is as old as its timestamp says. `now` in seconds since 1970.
    fn position_at(&self, now: f64) -> f64 {
        let stamp = self.stamp - 11_644_473_600.0;
        let age = if self.playing && stamp > 1e9 { (now - stamp).clamp(0.0, 6.0 * 3600.0) } else { 0.0 };
        (self.position + age).max(0.0)
    }
}

/// How long a new player gets to tell of itself before it is asked from outside its events.
const SETTLE: Duration = Duration::from_millis(40);

/// A player and the last thing it told.
struct Source {
    key: u64,
    app: String,
    session: Session,
    seen: Arc<Mutex<Option<Seen>>>,
    /// Until it tells something, ask once at this moment.
    ask_at: Option<Instant>,
    tokens: [i64; 2],
}
impl Source {
    fn new(key: u64, session: Session, tx: &Sender<Cmd>) -> Result<Self> {
        let app = session.SourceAppUserModelId()?.to_string();
        let seen = Arc::new(Mutex::new(None));
        let tell = |c: Cmd| {
            let (tx, seen) = (tx.clone(), seen.clone());
            move |s: Option<&Session>| {
                if let Some(new) = s.and_then(|s| Seen::ask(s).ok()) {
                    *seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(new);
                }
                let _ = tx.send(c);
            }
        };
        let (a, b) = (tell(Cmd::Players), tell(Cmd::Changed));
        let played = session.PlaybackInfoChanged(&TypedEventHandler::new(move |s: Ref<Session>, _| {
            a(s.as_ref());
            Ok(())
        }))?;
        let mut me = Self { key, app, session, seen, ask_at: Some(Instant::now() + SETTLE), tokens: [played, 0] };
        me.tokens[1] = me.session.TimelinePropertiesChanged(&TypedEventHandler::new(move |s: Ref<Session>, _| {
            b(s.as_ref());
            Ok(())
        }))?;
        Ok(me)
    }
    fn seen(&self) -> Option<Seen> {
        *self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// When it has to be asked, if it said nothing so far.
    fn due(&self) -> Option<Instant> {
        self.ask_at.filter(|_| self.seen().is_none())
    }
    /// A player that is paused may tell nothing for hours, so the first time there is no event to wait for.
    fn first(&mut self) {
        self.ask_at = None;
        if let Ok(new) = Seen::ask(&self.session) {
            // What it told meanwhile is newer.
            self.seen.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(new);
        }
    }

    fn state(&self) -> Option<Player> {
        let s = self.seen()?;
        Some(Player {
            key: self.key,
            app: self.app.clone(),
            playing: s.playing,
            can_play_pause: s.can_toggle || if s.playing { s.can_pause } else { s.can_play },
            can_prev: s.can_prev,
            can_next: s.can_next,
        })
    }

    fn press(&self, button: Button) -> Result<()> {
        let s = &self.session;
        let Some(c) = self.seen() else { return Ok(()) };
        match button {
            Button::Previous if c.can_prev => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.can_next => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if c.playing && c.can_pause => {
                s.TryPauseAsync()?;
            }
            Button::Play if !c.playing && c.can_play => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if c.playing == (button == Button::Pause) && c.can_toggle => {
                s.TryTogglePlayPauseAsync()?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens[0]);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[1]);
    }
}

const TICKS: f64 = 1e7;

fn cover(r: &IRandomAccessStreamReference) -> Option<Pixels> {
    let s = r.OpenReadAsync().ok()?.join().ok()?;
    let n = s.Size().ok()?;
    if n == 0 || n > 20_000_000 {
        return None;
    }
    let rd = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    rd.LoadAsync(n as u32).ok()?.join().ok()?;
    let mut b = vec![0u8; n as usize];
    rd.ReadBytes(&mut b).ok()?;
    image::decode(&b, 400).ok()
}

/// The player on show: its title and cover matter too.
struct Watch {
    /// Its own: the current session of Windows is another object than the same one in the list.
    source: Source,
    token: i64,
}
impl Watch {
    /// `known` is what this very session told before, if it is one of the list.
    fn new(session: Session, known: Option<Seen>, tx: &Sender<Cmd>) -> Result<Watch> {
        let source = Source::new(0, session, tx)?;
        if let Some(k) = known {
            source.seen.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(k);
        }
        let tx = tx.clone();
        let token = source.session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Song);
            Ok(())
        }))?;
        Ok(Watch { source, token })
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.source.session.RemoveMediaPropertiesChanged(self.token);
    }
}

fn track(s: &Source, song: &(String, String, Option<Arc<Pixels>>), sources: usize) -> Option<Track> {
    let c = s.seen()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    Some(Track {
        app: s.app.clone(),
        title: song.0.clone(),
        artist: song.1.clone(),
        cover: song.2.clone(),
        playing: c.playing,
        position: c.position_at(now),
        duration: c.length.max(0.0),
        at: Instant::now(),
        can_next: c.can_next,
        can_prev: c.can_prev,
        can_seek: c.can_seek && c.length > 0.0,
        sources,
    })
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("media", move || {
        let Ok(m) = Manager::RequestAsync().and_then(|a| a.join()) else { return };
        let send = own.clone();
        let _ = m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let send = own.clone();
        let _ = m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let mut watch: Option<Watch> = None;
        let mut picked: Option<String> = None;
        let mut song = (String::new(), String::new(), None);
        let mut last: Option<Track> = None;
        let mut cmd = Cmd::Sessions;
        let mut sources: Vec<Source> = Vec::new();
        let mut players = Vec::new();
        let mut sequence = 0;
        loop {
            if cmd == Cmd::Sessions {
                let all: Vec<Session> = m.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
                let mut old = std::mem::take(&mut sources);
                sources = all
                    .into_iter()
                    .filter_map(|s| {
                        // One that is still there keeps what it told; asking again is what must be avoided.
                        if let Some(i) = old.iter().position(|o| o.session == s) {
                            return Some(old.swap_remove(i));
                        }
                        // A stale preview click must never control a replacement session.
                        sequence += 1;
                        Source::new(sequence, s, &own).ok()
                    })
                    .collect();
            }
            if let Cmd::Preview(key, button) = cmd {
                if let Some(p) = sources.iter().find(|p| p.key == key) {
                    let _ = p.press(button);
                }
            }
            // New ones speak in a moment; until then the buttons stay as they are, so they do not blink.
            if sources.iter().all(|s| s.due().is_none()) {
                let next: Vec<_> = sources.iter().filter_map(Source::state).collect();
                if players != next {
                    players = next;
                    post_players(players.clone());
                }
            }
            if cmd == Cmd::Other && sources.len() > 1 {
                let at = watch.as_ref().and_then(|w| sources.iter().position(|s| s.app == w.source.app)).unwrap_or(0);
                picked = Some(sources[(at + 1) % sources.len()].app.clone());
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Other) || watch.is_none() {
                let chosen = picked.as_ref().and_then(|p| sources.iter().find(|s| s.app == *p).map(|s| s.session.clone())).or_else(|| m.GetCurrentSession().ok());
                let same = matches!((&watch, &chosen), (Some(w), Some(c)) if w.source.session == *c);
                if !same {
                    watch = chosen.and_then(|c| {
                        let known = sources.iter().find(|s| s.session == c).and_then(Source::seen);
                        Watch::new(c, known, &own).ok()
                    });
                    cmd = Cmd::Song;
                }
            }
            if let Some(w) = &watch {
                let s = &w.source.session;
                let _ = match cmd {
                    Cmd::Toggle => s.TryTogglePlayPauseAsync().map(|_| ()),
                    Cmd::Next => s.TrySkipNextAsync().map(|_| ()),
                    Cmd::Prev => s.TrySkipPreviousAsync().map(|_| ()),
                    Cmd::Seek(t) => s.TryChangePlaybackPositionAsync((t * TICKS) as i64).map(|_| ()),
                    _ => Ok(()),
                };
                if cmd == Cmd::Song {
                    if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                        let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
                        let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
                        let new = p.Thumbnail().ok().and_then(|t| cover(&t));
                        // Keep the same picture object when nothing changed, so nothing is redrawn.
                        let keep = song.0 == title && song.1 == artist && song.2.as_deref() == new.as_ref();
                        if !keep {
                            song = (title, artist, new.map(Arc::new));
                        }
                    }
                }
            } else {
                song = Default::default();
            }
            let shown = watch.as_ref().map(|w| &w.source);
            let now = shown.and_then(|s| track(s, &song, sources.len())).filter(|t| !t.title.is_empty());
            // A new player speaks in a moment; until then the last song stays, so the pill does not blink.
            if now != last && shown.and_then(Source::due).is_none() {
                last = now.clone();
                post(now);
            }
            cmd = match sources.iter().chain(watch.as_ref().map(|w| &w.source)).filter_map(Source::due).min() {
                None => match rx.recv() {
                    Ok(c) => c,
                    Err(_) => break,
                },
                Some(due) => match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => {
                        let now = Instant::now();
                        sources.iter_mut().chain(watch.as_mut().map(|w| &mut w.source)).filter(|s| s.due().is_some_and(|d| d <= now)).for_each(Source::first);
                        Cmd::Players
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                },
            };
            // Players announce every change several times over.
            while cmd == Cmd::Changed {
                match rx.try_recv() {
                    Ok(c) => cmd = c,
                    Err(_) => break,
                }
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_correction_is_news() {
        let at = Instant::now();
        let t = |position| Track { app: "x".into(), title: "Song".into(), artist: "Someone".into(), cover: None, playing: true, position, duration: 200.0, at, can_next: true, can_prev: true, can_seek: true, sources: 1 };
        assert!(t(10.0) == t(10.1), "the same moment, read twice");
        assert!(t(10.0) != t(10.8), "the sound began later than was said");
    }

    #[test]
    fn the_position_grows_with_its_age() {
        let now = 1_800_000_000.0;
        let s = Seen { playing: true, position: 30.0, stamp: now + 11_644_473_600.0 - 5.0, ..Default::default() };
        assert!((s.position_at(now) - 35.0).abs() < 0.01);
        assert_eq!(Seen { playing: false, ..s }.position_at(now), 30.0, "a pause stands still");
        assert_eq!(Seen { stamp: 0.0, ..s }.position_at(now), 30.0, "no moment was told");
        assert_eq!(s.position_at(now - 60.0), 30.0, "a clock that was set back");
    }
}
