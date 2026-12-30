//! What a running player says about itself, for `dots-player ctl status`.

use std::collections::HashMap;
use std::time::Duration;

use gstreamer::glib;
use mpris_server::zbus::{self, OwnedVariant, Proxy};
use serde_json::json;

use crate::timetext::time_text;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub player: String,
    pub state: String,
    pub track: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub file: Option<String>,
    /// In seconds.
    pub position: f64,
    pub length: Option<f64>,
    /// 1.0 is 100%.
    pub volume: f64,
    pub speed: f64,
    pub repeat: &'static str,
    pub is_shuffled: bool,
    pub is_fullscreen: bool,
}

impl Report {
    pub async fn read(player: &Proxy<'_>, program: &Proxy<'_>) -> zbus::Result<Self> {
        let metadata: HashMap<String, OwnedVariant> = player.get_property("Metadata").await?;
        let text = |key: &str| metadata.get(key).and_then(|value| String::try_from(value.clone()).ok());
        let artists = metadata
            .get("xesam:artist")
            .and_then(|value| Vec::<String>::try_from(value.clone()).ok());
        let track = metadata.get("mpris:trackid").and_then(|value| {
            let path = value.downcast_ref::<zbus::ObjectPath>().ok()?;
            Some(path.to_string())
        });
        let length = metadata.get("mpris:length").and_then(|value| i64::try_from(value).ok());
        let repeat: String = player.get_property("LoopStatus").await?;
        Ok(Self {
            player: player.destination().to_string(),
            state: player.get_property::<String>("PlaybackStatus").await?.to_lowercase(),
            track: track.unwrap_or_default(),
            title: text("xesam:title"),
            artist: artists.map(|artists| artists.join(", ")),
            album: text("xesam:album"),
            file: text("xesam:url").and_then(|uri| {
                let (path, _) = glib::filename_from_uri(&uri).ok()?;
                Some(path.to_string_lossy().into_owned())
            }),
            position: player.get_property::<i64>("Position").await? as f64 / 1e6,
            length: length.map(|length| length as f64 / 1e6),
            volume: player.get_property("Volume").await?,
            speed: player.get_property("Rate").await?,
            repeat: match repeat.as_str() {
                "Track" => "one",
                "Playlist" => "all",
                _ => "off",
            },
            is_shuffled: player.get_property("Shuffle").await?,
            is_fullscreen: program.get_property("Fullscreen").await?,
        })
    }

    pub fn json(&self) -> String {
        json!({
            "player": self.player,
            "state": self.state,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "file": self.file,
            "position": self.position,
            "length": self.length,
            "volume": (self.volume * 100.0).round() as i64,
            "speed": self.speed,
            "repeat": self.repeat,
            "shuffle": self.is_shuffled,
            "fullscreen": self.is_fullscreen,
        })
        .to_string()
    }

    /// Two lines for people.
    pub fn text(&self) -> String {
        let Some(title) = &self.title else {
            return format!("{}, no file", self.state);
        };
        let by = self
            .artist
            .as_ref()
            .map(|artist| format!(" by {artist}"))
            .unwrap_or_default();
        let time = |seconds: f64| time_text(Duration::try_from_secs_f64(seconds).unwrap_or_default());
        let length = self
            .length
            .map(|length| format!(" / {}", time(length)))
            .unwrap_or_default();
        format!(
            "{title}{by}\n{}, {}{length}, volume {:.0}%, speed {}x, repeat {}, shuffle {}",
            self.state,
            time(self.position),
            self.volume * 100.0,
            self.speed,
            self.repeat,
            if self.is_shuffled { "on" } else { "off" },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_tell_people_and_programs() {
        let report = Report {
            state: "playing".to_owned(),
            title: Some("Õhtu \"live\"".to_owned()),
            artist: Some("Someone".to_owned()),
            position: 62.4,
            length: Some(180.0),
            volume: 0.8,
            speed: 1.5,
            repeat: "all",
            ..Report::default()
        };
        assert_eq!(
            report.text(),
            "Õhtu \"live\" by Someone\nplaying, 1:02 / 3:00, volume 80%, speed 1.5x, repeat all, shuffle off"
        );
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["title"], "Õhtu \"live\"");
        assert_eq!(
            (&json["volume"], &json["album"]),
            (&json!(80), &serde_json::Value::Null)
        );
        assert_eq!(
            Report {
                state: "stopped".to_owned(),
                ..Report::default()
            }
            .text(),
            "stopped, no file"
        );
    }
}
