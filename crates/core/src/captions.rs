//! SubRip (.srt) and WebVTT (.vtt) in, SubRip out.
pub const MAX_CUES: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
pub struct Cue { pub start: f64, pub end: f64, pub text: String }
#[derive(Debug, Default, PartialEq)]
pub struct Parsed { pub cues: Vec<Cue>, pub skipped: usize, pub truncated: usize }

fn stamp(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.len() > 40 { return None; }
    let s = s.split_whitespace().next()?;
    let (hms, frac) = s.rsplit_once([',', '.'])?;
    if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let ms: f64 = format!("0.{frac}").parse().ok()?;
    let parts: Vec<&str> = hms.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|p| p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit())) { return None; }
    let n = parts.iter().try_fold(0.0, |a, p| p.parse::<f64>().ok().map(|v| a * 60.0 + v))?;
    Some(n + ms)
}
/// Removes real tags (`<b>`, `</i>`, `<v Name>`, `<00:01.000>`), never a lone `<`.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '<' {
            let j = i + 1 + usize::from(b.get(i + 1) == Some(&'/'));
            if b.get(j).is_some_and(|c| c.is_ascii_alphanumeric()) {
                if let Some(k) = b[j..].iter().take(200).position(|c| matches!(c, '<' | '>' | '\n')) {
                    if b[j + k] == '>' { i = j + k + 1; continue; }
                }
            }
        }
        out.push(b[i]); i += 1;
    }
    out
}
/// WebVTT writes some signs as words.
fn plain_signs(s: &str) -> String {
    // (`&amp;` last, or `&amp;lt;` would become a sign it was not.)
    [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&lrm;", ""), ("&rlm;", ""), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")].iter().fold(s.to_owned(), |t, (a, b)| t.replace(a, b))
}
pub fn parse(raw: &str) -> Parsed {
    let text = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Parsed::default();
    let vtt = text.starts_with("WEBVTT");
    // A line that looks empty is: many files have a space there.
    let text = text.split('\n').map(|l| if l.trim().is_empty() { "" } else { l }).collect::<Vec<_>>().join("\n");
    for block in text.split("\n\n") {
        let block = block.trim();
        if block.is_empty() || block.starts_with("WEBVTT") { continue; }
        if ["NOTE", "STYLE", "REGION"].iter().any(|k| block.strip_prefix(k).is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace))) { continue; }
        let lines: Vec<&str> = block.split('\n').collect();
        let cue = lines.iter().position(|l| l.contains("-->")).and_then(|i| {
            let (a, b) = lines[i].split_once("-->")?;
            let (start, end) = (stamp(a)?, stamp(b)?);
            let text = strip_tags(&lines[i + 1..].join("\n"));
            let text: String = if vtt { plain_signs(&text) } else { text }.trim().chars().take(crate::model::MAX_TEXT).collect();
            (end > start && !text.is_empty()).then_some(Cue { start, end, text })
        });
        match cue { Some(c) => out.cues.push(c), None => out.skipped += 1 }
    }
    out.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    out.truncated = out.cues.len().saturating_sub(MAX_CUES);
    out.cues.truncate(MAX_CUES);
    out
}
pub fn to_srt(cues: &[Cue]) -> String {
    let f = |t: f64| { let ms = (t.max(0.0) * 1000.0).round() as u64; format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000) };
    cues.iter().enumerate().map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, f(c.start), f(c.end), c.text.split('\n').filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_and_vtt() {
        let p = parse("\u{feff}1\r\n00:00:01,000 --> 00:00:04,000\r\nHello <b>there</b>\r\n\r\n2\r\n00:00:04,500 --> 00:00:07,200\r\n5 < 6\r\nand 7 > 3\r\n");
        assert_eq!(p.cues.len(), 2);
        assert_eq!(p.cues[0], Cue { start: 1.0, end: 4.0, text: "Hello there".into() });
        assert_eq!(p.cues[1].text, "5 < 6\nand 7 > 3");
        let v = parse("WEBVTT\n\nNOTE hi\n\n00:01.500 --> 00:03.000 align:start\n<v Ann>Hi\n\nbroken\n\n00:05.0 --> 00:04.0\nbackwards");
        assert_eq!(v.cues, vec![Cue { start: 1.5, end: 3.0, text: "Hi".into() }]);
        assert_eq!(v.skipped, 2);
    }
    #[test]
    fn round_trip_and_limits() {
        let cues: Vec<Cue> = (0..2100).map(|i| Cue { start: i as f64, end: i as f64 + 0.5, text: format!("line {i}") }).collect();
        let p = parse(&to_srt(&cues));
        assert_eq!((p.cues.len(), p.truncated), (2000, 100));
        assert_eq!(p.cues[1999], cues[1999]);
        for junk in ["", "-->", "-->\n-->", "1\n99:99 --> x\n", "<<<<>>>>", "00:00:00,000 --> 00:00:01,000\n<b"] { parse(junk); }
    }
}
