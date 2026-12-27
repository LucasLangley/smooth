//! The words of a song, with the moment each line is sung, as LRCLIB knows them.
//!
//! Reading them follows pull request 11 of fursonek/smooth, by Tanuj Sood, under the GPL 3.
use serde_json::Value;

const MOST_LINES: usize = 1000;
const LONGEST: usize = 240;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    /// Seconds from the start and the words, in order. No words: nobody sings.
    lines: Vec<(f64, String)>,
}
impl Lyrics {
    /// The line that is sung at this moment, and what comes after it.
    pub fn at(&self, position: f64) -> (&str, &str) {
        let next = self.lines.partition_point(|l| l.0 <= position);
        let now = next.checked_sub(1).map_or("", |i| &self.lines[i].1);
        (now, self.lines[next..].iter().map(|l| l.1.as_str()).find(|l| !l.is_empty()).unwrap_or(""))
    }
    /// Seconds until the next line.
    pub fn wait(&self, position: f64) -> Option<f64> {
        self.lines.get(self.lines.partition_point(|l| l.0 <= position)).map(|l| l.0 - position)
    }
}

/// Whether a song of this length is the recording the words were asked for. The clip of a song has other moments.
pub fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= 3.0
}

/// Where to ask for a song. `None` if too little is known about it, or if it is too short to be one.
pub fn address(title: &str, artist: &str, seconds: f64) -> Option<String> {
    let (title, artist) = (title.trim(), artist.trim());
    if title.is_empty() || artist.is_empty() || !(20.0..3600.0).contains(&seconds) {
        return None;
    }
    let e = crate::search::encode;
    Some(format!("https://lrclib.net/api/get?track_name={}&artist_name={}&duration={}", e(title), e(artist), seconds.round() as i64))
}

/// Where to look when LRCLIB does not know the song by exactly this name: it may have it as "Song (Something)".
pub fn elsewhere(title: &str, artist: &str) -> Option<String> {
    let (title, artist) = (core(title), artist.split([',', '&', ';']).next().unwrap_or("").trim());
    let e = crate::search::encode;
    (!title.is_empty() && !artist.is_empty()).then(|| format!("https://lrclib.net/api/search?track_name={}&artist_name={}", e(title), e(artist)))
}
/// Out of what was found there, the same song: the same name, one of its artists, and as long, or the moments would be wrong.
pub fn pick(json: &str, title: &str, artist: &str, seconds: f64) -> Option<Lyrics> {
    let all: Vec<Value> = serde_json::from_str(json).ok()?;
    let (title, artist) = (plain(core(title)), plain(artist));
    let text = |v: &Value, k: &str| plain(v.get(k).and_then(Value::as_str).unwrap_or(""));
    let mut same: Vec<(f64, &Value)> = all
        .iter()
        .filter(|v| v.get("trackName").and_then(Value::as_str).is_some_and(|t| plain(core(t)) == title))
        .filter(|v| Some(text(v, "artistName")).is_some_and(|a| !a.is_empty() && !artist.is_empty() && (a.contains(&artist) || artist.contains(&a))))
        .filter_map(|v| Some(((v.get("duration")?.as_f64()? - seconds).abs(), v)))
        .filter(|v| same_length(v.0, 0.0))
        .collect();
    same.sort_by(|a, b| a.0.total_cmp(&b.0));
    same.into_iter().find_map(|v| words(v.1))
}
/// A title without what is in brackets behind it.
fn core(title: &str) -> &str {
    let end = [" (", " ["].iter().filter_map(|b| title.find(b)).min().unwrap_or(title.len());
    title[..end].trim()
}
fn plain(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// What LRCLIB answers. Words without their moments are of no use here.
pub fn read(json: &str) -> Option<Lyrics> {
    words(&serde_json::from_str(json).ok()?)
}
fn words(v: &Value) -> Option<Lyrics> {
    let mut lines = vec![];
    for line in v.get("syncedLyrics")?.as_str()?.lines() {
        // The same words may be sung more than once: [00:10.00][00:20.00]Again
        let (mut rest, mut times) = (line.trim(), vec![]);
        while let Some((time, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = seconds(time) else { break };
            times.push(t);
            rest = after.trim_start();
        }
        let words: String = rest.chars().filter(|c| !c.is_control()).take(LONGEST).collect();
        lines.extend(times.into_iter().map(|t| (t, words.clone())));
        if lines.len() >= MOST_LINES {
            lines.truncate(MOST_LINES);
            break;
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines.iter().any(|l| !l.1.is_empty()).then_some(Lyrics { lines })
}
/// `01:23.45`
fn seconds(s: &str) -> Option<f64> {
    let (m, s) = s.split_once(':')?;
    let (m, s): (u32, f64) = (m.trim().parse().ok()?, s.trim().parse().ok()?);
    (0.0..60.0).contains(&s).then_some(m as f64 * 60.0 + s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_song() {
        let l = read(r#"{"syncedLyrics":"[ar:Someone]\n[00:05.50] First\n[00:10.00][00:20.00]Again\n[00:12.00]\n[00:15.25]Middle"}"#).unwrap();
        assert_eq!(l.at(0.0), ("", "First"));
        assert_eq!(l.at(5.5), ("First", "Again"));
        assert_eq!(l.at(13.0), ("", "Middle"), "nobody sings");
        assert_eq!(l.at(99.0), ("Again", ""));
        assert_eq!((l.wait(5.0), l.wait(12.0), l.wait(20.0)), (Some(0.5), Some(3.25), None));
    }
    #[test]
    fn a_clip_is_another_recording() {
        assert!(same_length(174.0, 173.2) && same_length(200.0, 203.0));
        assert!(!same_length(174.0, 319.2) && !same_length(0.0, 200.0) && !same_length(f64::NAN, 200.0));
    }
    #[test]
    fn nothing_without_moments() {
        for t in ["", "[]", "{}", r#"{"syncedLyrics":null,"plainLyrics":"a\nb"}"#, r#"{"syncedLyrics":"a\n[x:y]b"}"#, r#"{"syncedLyrics":"[00:01.00]\n[00:75.00]b\n[-1:00]c"}"#] {
            assert_eq!(read(t), None, "{t}");
        }
    }
    #[test]
    fn asks_only_about_songs() {
        assert_eq!(address(" A & B", "Zé", 201.6).unwrap(), "https://lrclib.net/api/get?track_name=A%20%26%20B&artist_name=Z%C3%A9&duration=202");
        for (t, a, s) in [("", "b", 200.0), ("a", " ", 200.0), ("a", "b", 0.0), ("a", "b", f64::NAN), ("a", "b", 9000.0)] {
            assert_eq!(address(t, a, s), None);
        }
    }
    #[test]
    fn finds_the_song_under_a_longer_name() {
        assert_eq!(elsewhere("My Way (Official Video)", "A Band & B").unwrap(), "https://lrclib.net/api/search?track_name=My%20Way&artist_name=A%20Band");
        assert_eq!((elsewhere("(x)", " & b"), elsewhere("", "a")), (None, None));
        let one = |t: &str, a: &str, d: f64, w: &str| format!(r#"{{"trackName":"{t}","artistName":"{a}","duration":{d},"syncedLyrics":"[00:01.00]{w}"}}"#);
        let all = format!("[{}]", [one("Other", "A Band", 157.0, "no"), one("My way (Toga)", "a band", 156.0, "yes"), one("My Way", "Someone", 157.0, "no"), one("My Way", "A Band", 190.0, "no")].join(","));
        assert_eq!(pick(&all, "My Way", "A Band & B", 157.4).unwrap().at(2.0).0, "yes");
        assert_eq!((pick(&all, "My Way", "A Band", 230.0), pick(&all, "My Way", "", 157.0), pick("{}", "a", "b", 1.0)), (None, None, None));
    }
    #[test]
    fn an_endless_answer_ends() {
        let t = format!("[00:01.00]{}\\n", "x".repeat(500)).repeat(3000);
        let l = read(&format!(r#"{{"syncedLyrics":"{t}"}}"#)).unwrap();
        assert_eq!((l.lines.len(), l.lines[0].1.len()), (MOST_LINES, LONGEST));
    }
}
