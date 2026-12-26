//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::looks::Looks;
use smooth_core::toast::{face, lines, link, Face};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};
use windows::core::*;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
}

/// The list that Windows itself keeps.
fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}
type Stamp = (u64, SystemTime);
/// Changes whenever a notification comes or goes, and costs next to nothing to ask for. The time in the
/// folder lags behind, only an open file tells the real one.
fn stamp() -> Option<(Stamp, Option<Stamp>)> {
    let of = |p: PathBuf| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let db = database()?;
    // New entries go to a second file first, which is not always there.
    Some((of(db.clone())?, of(db.with_extension("db-wal"))))
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
fn read(ids: &[u32], known: &[Note]) -> Option<Vec<Note>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    let db = Db::open(&database()?)?;
    let mut out = vec![];
    for id in ids {
        let Some([xml, sender, at]) = db.rows(ONE, *id as i64)?.pop().and_then(|r| <[String; 3]>::try_from(r).ok()) else { continue };
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id: *id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            face: face(&xml),
            link: link(&xml),
        });
    }
    Some(out)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification) -> Result<Note> {
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo().ok();
    let mut lines = vec![];
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            let t = t.Text()?.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    Ok(Note {
        id: n.Id()?,
        app: info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default(),
        aumid: info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default(),
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
    })
}

/// Removing or clearing a notification through the listener does not always take: Windows keeps handing
/// the same ones back, so they would reappear. We remember the ones the user got rid of and leave them out.
/// Which one it was is told by its number and the time it came, so a later one with the same number is
/// another one, and nothing has to be forgotten because Windows left it out of the list for a moment.
/// The file keeps these two numbers and nothing of what was said.
struct Gone {
    list: Vec<(u32, i64)>,
    file: PathBuf,
}
impl Gone {
    /// Windows itself drops the oldest long before.
    const MOST: usize = 2000;
    fn load(file: PathBuf) -> Gone {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let list = text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(id, at)| Some((id.parse().ok()?, at.parse().ok()?))).collect();
        Gone { list, file }
    }
    /// The two ways to read a notification may round its time differently.
    fn has(&self, id: u32, at: i64) -> bool {
        self.list.iter().any(|g| g.0 == id && (g.1 - at).abs() <= 2)
    }
    fn add(&mut self, id: u32, at: i64) {
        if !self.has(id, at) {
            self.list.push((id, at));
        }
    }
    fn save(&mut self) {
        let over = self.list.len().saturating_sub(Self::MOST);
        self.list.drain(..over);
        let text: String = self.list.iter().map(|(id, at)| format!("{id} {at}\n")).collect();
        let _ = smooth_core::store::write_atomic(&self.file, text.as_bytes());
    }
}
/// What the user wants gone, before Windows is asked for the list again. One look takes seconds when there
/// are many, so everything that has been clicked meanwhile counts at once; otherwise the answer to the first
/// click would bring back what the later ones removed.
fn obey(cmds: impl Iterator<Item = Cmd>, last: &[Note], gone: &mut Gone, mut tell: impl FnMut(Cmd)) -> bool {
    let cmds: Vec<Cmd> = cmds.filter(|c| !matches!(c, Cmd::Look)).collect();
    for c in &cmds {
        match c {
            Cmd::Look => {}
            Cmd::Remove(id) => last.iter().filter(|n| n.id == *id).for_each(|n| gone.add(*id, n.at)),
            // Those on show, not one that has come since and nobody has seen.
            Cmd::Clear => last.iter().for_each(|n| gone.add(n.id, n.at)),
        }
    }
    if cmds.is_empty() {
        return false;
    }
    // Written down first: telling Windows can take a while.
    gone.save();
    cmds.into_iter().for_each(&mut tell);
    true
}

/// `file`: where to remember what the user got rid of.
pub fn start(post: Post<Event>, file: PathBuf) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("notifications", move || {
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let allowed = |s: Result<UserNotificationListenerAccessStatus>| s.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed);
        if !allowed(l.GetAccessStatus()) && !allowed(l.RequestAccessAsync().and_then(|a| a.join())) {
            post(Event::Denied);
        }
        let mut last: Vec<Note> = vec![];
        // What there was at the last look, words or not.
        let (mut looked, mut late): (Vec<u32>, u32) = (vec![], 0);
        let mut seen: Option<HashSet<u32>> = None;
        let mut gone = Gone::load(file);
        // Still to be done, if the look right after it fails.
        let mut forced = false;
        let tell = |c: Cmd| {
            let _ = match c {
                Cmd::Remove(id) => l.RemoveNotification(id),
                _ => l.ClearNotifications(),
            };
        };
        let mut looks = Looks::default();
        loop {
            // The change event only works for packaged apps, so look every now and then. Every notification
            // there is costs several calls into another process, so ask first whether anything was written.
            match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(c) => {
                    forced |= obey(std::iter::once(c).chain(rx.try_iter()), &last, &mut gone, tell);
                    looks.again();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            // Before the look: what is written during it counts for the next one.
            if !looks.due(stamp()) {
                continue;
            }
            if !allowed(l.GetAccessStatus()) {
                looks.again();
                continue;
            }
            let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) else {
                looks.again();
                continue;
            };
            let ids: Vec<u32> = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
            if !forced && seen.is_some() && ids.len() == looked.len() && ids.iter().all(|i| looked.contains(i)) {
                continue;
            }
            let mut now = match read(&ids, &last) {
                Some(v) => v,
                None if late < 5 => {
                    late += 1;
                    looks.again();
                    continue;
                }
                None => list.into_iter().filter_map(|n| ask(&n).ok()).collect(),
            };
            // One that is not written down yet is there the next time. If it never is, that is that.
            late = if now.len() < ids.len() && late < 5 { late + 1 } else { 0 };
            looked = if late == 0 {
                ids
            } else {
                looks.again();
                vec![]
            };
            forced = false;
            now.retain(|n| !n.title.is_empty() || !n.body.is_empty());
            // More may have been clicked away during the look.
            if obey(rx.try_iter(), &last, &mut gone, tell) {
                looks.again();
                forced = true;
            }
            // Leave out the ones the user got rid of, so a closed panel stays cleared.
            now.retain(|n| !gone.has(n.id, n.at));
            now.sort_by_key(|n| std::cmp::Reverse(n.at));
            let ids: HashSet<u32> = now.iter().map(|n| n.id).collect();
            // What was there before we started is not news.
            let new = seen.as_ref().map_or(vec![], |s| ids.difference(s).copied().collect());
            seen = Some(ids);
            if now != last {
                last = now.clone();
                post(Event::All(now, new));
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, at: i64) -> Note {
        Note { id, app: String::new(), aumid: String::new(), title: "x".into(), body: String::new(), at, face: None, link: None }
    }
    fn gone(name: &str) -> Gone {
        let file = std::env::temp_dir().join(format!("smooth-gone-{}-{name}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        Gone::load(file)
    }

    #[test]
    fn what_was_clicked_away_stays_away() {
        let mut g = gone("away");
        let last = [note(1, 100), note(2, 200), note(3, 300)];
        let mut told = 0;
        // Three quick clicks count at once, whatever Windows does with them.
        assert!(obey([Cmd::Remove(1), Cmd::Look, Cmd::Remove(3), Cmd::Remove(9)].into_iter(), &last, &mut g, |_| told += 1));
        assert_eq!((g.has(1, 100), g.has(2, 200), g.has(3, 300), told), (true, false, true, 3));
        // The same number for something new.
        assert!(!g.has(1, 5000));
        // And after a restart.
        let again = Gone::load(g.file.clone());
        assert_eq!(again.list, g.list);
        let _ = std::fs::remove_file(&g.file);
    }
    #[test]
    fn clearing_spares_what_nobody_has_seen() {
        let mut g = gone("clear");
        assert!(!obey([Cmd::Look].into_iter(), &[note(1, 100)], &mut g, |_| ()));
        assert!(obey([Cmd::Clear].into_iter(), &[note(1, 100), note(2, 200)], &mut g, |_| ()));
        assert!(g.has(1, 100) && g.has(2, 200) && !g.has(4, 400));
        let _ = std::fs::remove_file(&g.file);
    }
    #[test]
    fn the_list_does_not_grow_for_ever() {
        let mut g = gone("most");
        (0..Gone::MOST as u32 + 5).for_each(|i| g.add(i, i as i64 * 10));
        g.save();
        assert_eq!((g.list.len(), g.has(4, 40), g.has(5, 50)), (Gone::MOST, false, true));
        std::fs::write(&g.file, "1 2\nrubbish\n3\n-4 5\n6 7\n").unwrap();
        assert_eq!(Gone::load(g.file.clone()).list, [(1, 2), (6, 7)]);
        let _ = std::fs::remove_file(&g.file);
    }
}
