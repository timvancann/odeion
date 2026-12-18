//! Mouse instructions in Help. Search whole topics so a match on either
//! loop edge keeps both steps and the illustration together.
pub struct Topic {
    pub icon: &'static str,
    pub title: &'static str,
    pub steps: &'static [&'static str],
    keywords: &'static str,
    pub pin_example: bool,
}

const fn topic(icon: &'static str, title: &'static str, steps: &'static [&'static str], keywords: &'static str) -> Topic {
    Topic { icon, title, steps, keywords, pin_example: false }
}

const TOPICS: &[Topic] = &[
    Topic {
        pin_example: true,
        ..topic("repeat", "Loop between any two pins", &[
            "1. Right-click pin C and choose Start loop here (A).",
            "2. Right-click pin G and choose Loop from A to here (B).",
            "Playback starts at C, passes D, E and F, then jumps back at G.",
        ], "markers sections nonconsecutive arbitrary")
    },
    topic("bookmark-plus", "Mark a section as you listen", &[
        "Click Mark start in Practice to drop a lettered pin. Right-click it to rename it. Drag its label above the detail waveform to move it.",
    ], "markers pins"),
    topic("region-next", "Jump to a pin or loop to the next one", &[
        "Click a pin to jump there. Double-click to loop to the next pin. The last pin loops to the end of the song.",
    ], "markers sections pins"),
    topic("audio-waveform", "Draw and save a loop", &[
        "Drag across the detail waveform. Move either edge to adjust it. Click Save section to give the loop a name and keep both edges.",
    ], "selection range"),
    topic("zoom-in", "Zoom in and move around", &[
        "Scroll the wheel to zoom. Drag the box on the overview to look elsewhere without moving playback. Click Follow to return to the playhead.",
    ], "pan waveform"),
    topic("layers", "Play along with stems", &[
        "Drop stem files together on the waveform, then choose the new recording in the sidebar. Click M to mute a part or S to hear it alone.",
    ], "backing tracks solo mix"),
    topic("gauge", "Change practice speed", &[
        "Drag the speed slider or right-click it for presets. Click the percentage beside the player to switch between practice speed and full speed.",
    ], "slow down tempo"),
    topic("list-music", "Open a song in Practice", &[
        "In Library, click Practice on a song’s row. Click the cover to play or pause without leaving the list.",
    ], "library player"),
];

pub fn topics(query: &str) -> impl Iterator<Item = &'static Topic> {
    let query = query.to_lowercase().replace('-', " ");
    TOPICS.iter().filter(move |topic| {
        if query.is_empty() {
            return true;
        }
        let text = format!("mouse {} {} {}", topic.title, topic.steps.join(" "), topic.keywords)
            .to_lowercase().replace('-', " ");
        query.split_whitespace().all(|word| text.contains(word))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_keeps_both_ends_of_the_loop_together() {
        for query in ["pins", "markers", "right click", "RIGHT-CLICK", "loop from A", "nonconsecutive"] {
            let topic = topics(query).find(|t| t.pin_example).unwrap();
            assert!(topic.steps[0].contains("Start loop here (A)"));
            assert!(topic.steps[1].contains("Loop from A to here (B)"));
        }
        assert_eq!(topics("mute stems").count(), 1);
        assert_eq!(topics("no such gesture").count(), 0);
    }
}
