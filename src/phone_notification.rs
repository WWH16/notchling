//! Optional, privacy-limited push alerts delivered to ntfy's iOS and Android apps.

use std::thread;

use crate::config::Config;
use crate::http;

const SERVER: &str = "https://ntfy.sh";

/// Sends a generic phone alert in the background when a valid ntfy topic is configured.
pub fn send(title: &str, message: &str) {
    let config = Config::load();
    let Some(topic) = config.ntfy_topic() else {
        return;
    };
    let topic = topic.to_owned();
    let (title, message) = (title.to_owned(), message.to_owned());

    thread::spawn(move || {
        // shortcut: delivery failures are silent, add Settings health if users need diagnostics.
        let _ = http::agent()
            .post(&format!("{SERVER}/{topic}"))
            .header("X-Title", &title)
            .header("X-Priority", "5")
            .send(message);
    });
}
