use anyhow::{Result, anyhow};
use url::Url;

#[derive(Debug, Default)]
pub struct Playlist {
    pub segments: Vec<Url>,
    pub init: Option<Url>,
    pub variants: Vec<Url>,
}

pub fn parse(text: &str, base: &Url) -> Result<Playlist> {
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(anyhow!("not an m3u8 playlist"));
    }
    let mut out = Playlist::default();
    let mut expect_variant = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") {
            expect_variant = true;
            continue;
        }
        if line.starts_with("#EXT-X-MAP:") {
            if let Some(uri) = attr_uri(line) {
                if let Ok(u) = base.join(uri) {
                    if u.scheme() == "https" {
                        out.init = Some(u);
                    }
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Ok(u) = base.join(line) else { continue };
        if u.scheme() != "https" {
            continue;
        }
        if expect_variant {
            out.variants.push(u);
            expect_variant = false;
        } else {
            out.segments.push(u);
        }
        if out.segments.len() > 5000 || out.variants.len() > 32 {
            return Err(anyhow!("playlist too large"));
        }
    }
    if out.segments.is_empty() && out.variants.is_empty() {
        return Err(anyhow!("playlist has no segments"));
    }
    Ok(out)
}

fn attr_uri(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("#EXT-X-MAP:")?;
    let start = rest.find("URI=\"")? + 5;
    let rest = &rest[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_media_playlist() {
        let base = Url::parse("https://cf-hls-media.sndcdn.com/playlist/x/playlist.m3u8").unwrap();
        let text = "#EXTM3U\n#EXTINF:2,\nseg1.mp3\n#EXTINF:2,\nhttps://cf-hls-media.sndcdn.com/media/seg2.mp3\n";
        let p = parse(text, &base).unwrap();
        assert_eq!(p.segments.len(), 2);
        assert_eq!(
            p.segments[0].as_str(),
            "https://cf-hls-media.sndcdn.com/playlist/x/seg1.mp3"
        );
    }

    #[test]
    fn parses_init() {
        let base = Url::parse("https://x.sndcdn.com/a/playlist.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\nseg.m4s\n";
        let p = parse(text, &base).unwrap();
        assert!(p.init.is_some());
        assert_eq!(p.segments.len(), 1);
    }
}
