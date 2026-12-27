//! The graphics cards of a Linux computer that can read and write video.
//! Windows has one door for all of them; here every maker has its own.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Maker { Nvidia, Intel, Amd }
impl Maker { pub fn name(self) -> &'static str { match self { Maker::Nvidia => "NVIDIA", Maker::Intel => "Intel", Maker::Amd => "AMD" } } }
#[derive(Clone, Debug, PartialEq)]
pub struct Card { pub node: PathBuf, pub maker: Maker }

/// In the order the system numbers them. Others (virtual ones, for example) have
/// nothing to do with video and are left out.
pub fn cards() -> Vec<Card> { find(Path::new("/dev/dri"), Path::new("/sys/class/drm")) }
fn find(dev: &Path, sys: &Path) -> Vec<Card> {
    let mut v: Vec<(u32, Card)> = std::fs::read_dir(dev).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?; let n = name.strip_prefix("renderD")?.parse().ok()?;
        let maker = match std::fs::read_to_string(sys.join(&name).join("device/vendor")).ok()?.trim() { "0x10de" => Maker::Nvidia, "0x8086" => Maker::Intel, "0x1002" => Maker::Amd, _ => return None };
        Some((n, Card { node: dev.join(&name), maker }))
    }).collect();
    v.sort_by_key(|c| c.0); v.into_iter().map(|c| c.1).collect()
}

#[cfg(test)]
#[test]
fn only_real_cards_in_order() {
    let d = std::env::temp_dir().join(format!("kf-cards-{}", std::process::id())); let (dev, sys) = (d.join("dri"), d.join("drm")); std::fs::create_dir_all(&dev).unwrap();
    for (n, v) in [("renderD130", Some("0x1002\n")), ("renderD128", Some("0x10de\n")), ("renderD129", Some("0x8086\n")), ("renderD131", Some("0x1af4\n")), ("renderD132", None), ("card0", Some("0x8086\n")), ("renderDx", Some("0x8086\n"))] {
        std::fs::write(dev.join(n), "").unwrap(); if let Some(v) = v { std::fs::create_dir_all(sys.join(n).join("device")).unwrap(); std::fs::write(sys.join(n).join("device/vendor"), v).unwrap(); }
    }
    assert_eq!(find(&dev, &sys).iter().map(|c| c.maker).collect::<Vec<_>>(), [Maker::Nvidia, Maker::Intel, Maker::Amd]); assert!(find(&d.join("none"), &sys).is_empty());
    std::fs::remove_dir_all(d).unwrap();
}
