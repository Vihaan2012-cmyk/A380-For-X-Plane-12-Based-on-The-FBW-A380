//! FwsSoundManager.ts.

use crate::fwc::Shared;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    SingleChime,
    AuralWarning,
    SyntheticVoice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volume {
    Full,
    Attenuated,
    Silent,
}

struct Aural {
    key: &'static str,
    var: Option<&'static str>,
    wwise: Option<&'static str>,
    priority: i32,
    kind: Kind,
    length: Option<f64>,
    /// Repeated until stopped, with this pause, s.
    periodic_with_pause: Option<f64>,
    continuous: bool,
}

const fn lv(key: &'static str, var: &'static str, length: Option<f64>, priority: i32, kind: Kind, continuous: bool) -> Aural {
    Aural { key, var: Some(var), wwise: None, priority, kind, length, periodic_with_pause: None, continuous }
}

const fn ww(key: &'static str, event: &'static str, length: f64, priority: i32) -> Aural {
    Aural { key, var: None, wwise: Some(event), priority, kind: Kind::SyntheticVoice, length: Some(length), periodic_with_pause: None, continuous: false }
}

static AURALS: &[Aural] = &[
    lv("continuousRepetitiveChime", "A32NX_FWC_CRC", None, 5, Kind::AuralWarning, true),
    lv("singleChime", "A32NX_FWC_SC", Some(0.54), 0, Kind::SingleChime, false),
    lv("cavalryChargeOnce", "A32NX_FWC_CAVALRY_CHARGE", Some(0.9), 4, Kind::AuralWarning, false),
    lv("cavalryChargeCont", "A32NX_FWC_CAVALRY_CHARGE", None, 4, Kind::AuralWarning, true),
    lv("tripleClick", "A32NX_FMA_TRIPLE_CLICK", Some(0.62), 3, Kind::AuralWarning, false),
    lv("v1", "A32NX_AUDIO_V1_CALLOUT", Some(1.3), 1, Kind::SyntheticVoice, false),
    lv("runwayTooShort", "A32NX_AUDIO_ROW_RWY_TOO_SHORT", Some(1.6), 4, Kind::SyntheticVoice, true),
    lv("keepMaxReverse", KEEP_MAX_REVERSE, Some(1.4), 18, Kind::SyntheticVoice, false),
    lv("autoBrakeOff", "A32NX_AUDIO_AUTOBRAKE_OFF", Some(1.5), 17, Kind::SyntheticVoice, false),
    lv("setMaxReverse", "A32NX_AUDIO_ROW_SET_MAX_REVERSE", Some(1.62), 19, Kind::SyntheticVoice, false),
    lv("brakeMaxBraking", "A32NX_AUDIO_ROP_MAX_BRAKING", Some(3.1), 20, Kind::SyntheticVoice, true),
    lv("stall", "A32NX_AUDIO_ROP_MAX_BRAKING", Some(3.0), 5, Kind::SyntheticVoice, true),
    lv("cChordOnce", "A32NX_ALT_DEVIATION", Some(1.0), 3, Kind::AuralWarning, false),
    lv("cChordCont", "A32NX_ALT_DEVIATION", None, 3, Kind::AuralWarning, true),
    ww("minimums", "aural_minimumnew", 0.67, 15),
    ww("hundred_above", "aural_100above", 0.72, 16),
    Aural { key: "retard", var: None, wwise: Some("new_retard"), priority: 22, kind: Kind::SyntheticVoice, length: Some(0.9), periodic_with_pause: Some(0.2), continuous: false },
    ww("alt_2500", "new_2500", 1.1, 0),
    ww("alt_2500b", "new_2_500", 1.047, 1),
    ww("alt_2000", "new_2000", 0.72, 2),
    ww("alt_1000", "new_1000", 0.9, 3),
    ww("alt_500", "new_500", 0.6, 4),
    ww("alt_400", "new_400", 0.6, 5),
    ww("alt_300", "new_300", 0.6, 6),
    ww("alt_200", "new_200", 0.6, 7),
    ww("alt_100", "new_100", 0.6, 8),
    ww("alt_90", "90_380", 0.4, 8),
    ww("alt_80", "80_380", 0.4, 8),
    ww("alt_70", "70_380", 0.4, 8),
    ww("alt_60", "60_380", 0.4, 8),
    ww("alt_50", "50_380", 0.4, 9),
    ww("alt_40", "40_380", 0.4, 10),
    ww("alt_30", "30_380", 0.4, 11),
    ww("alt_20", "20_380", 0.4, 12),
    ww("alt_10", "10_380", 0.3, 13),
    ww("alt_5", "5_380", 0.3, 14),
];

const KEEP_MAX_REVERSE: &str = "A32NX_AUDIO_ROP_KEEP_MAX_REVERSE";

/// The sound key whose Wwise event is `event` (FBW's `FwsAuralsList`).
pub fn key_for_event(event: &str) -> Option<&'static str> {
    AURALS.iter().find(|a| a.wwise == Some(event)).map(|a| a.key)
}

fn aural(key: &str) -> Option<&'static Aural> {
    AURALS.iter().find(|a| a.key == key)
}

pub struct Sound {
    io: Shared,
    queue: Vec<&'static str>,
    single_chimes_pending: u32,
    current: Option<&'static str>,
    remaining: f64,
    keep_max_reverse: bool,
    /// The periodic sound to play again, and the pause left.
    repeat: Option<(&'static str, f64)>,
    /// Periodic sounds stopped since they were last asked for; one still waiting its turn plays once.
    stopped: Vec<&'static str>,
}

impl Sound {
    pub fn new(io: Shared) -> Self {
        let s = Self { io, queue: Vec::new(), single_chimes_pending: 0, current: None, remaining: 0., keep_max_reverse: false, repeat: None, stopped: Vec::new() };
        for a in AURALS {
            if let Some(var) = a.var {
                s.var(var, false);
            }
        }
        s
    }

    fn var(&self, name: &str, on: bool) {
        self.io.borrow_mut().var(&format!("L:{name}"), on as u8 as f64);
    }

    pub fn enqueue_sound(&mut self, key: &str) {
        let Some(s) = aural(key) else { return };
        self.stopped.retain(|k| *k != s.key);
        if self.current == Some(s.key) {
            return;
        }
        if s.kind == Kind::SingleChime {
            self.single_chimes_pending += 1;
        } else if !self.queue.contains(&s.key) {
            self.queue.push(s.key);
        }
    }

    pub fn dequeue_sound(&mut self, key: &str) {
        if self.current.is_some_and(|c| c == key && aural(c).is_some_and(|a| a.continuous)) {
            self.stop_current_sound();
        }
        self.queue.retain(|k| *k != key);
    }

    /// The condition of a periodic sound has ended: it finishes what it is saying and does not start again.
    pub fn stop_repeating(&mut self, key: &str) {
        self.repeat = self.repeat.filter(|(k, _)| *k != key);
        self.stopped.extend(aural(key).map(|s| s.key));
    }

    /// FlyByWire gives "RETARD" its pause but never repeats it. It then plays once, below 10 ft in an autoland,
    /// under the noise of the touchdown.
    fn repeat_periodic(&mut self, dt_ms: f64) {
        let Some((key, pause)) = &mut self.repeat else { return };
        if self.current == Some(*key) {
            return;
        }
        *pause -= dt_ms / 1000.;
        if *pause <= 0. {
            let key = *key;
            self.enqueue_sound(key);
        }
    }

    fn stop_current_sound(&mut self) {
        let Some(cur) = self.current else { return };
        let s = aural(cur).expect("aural");
        let Some(var) = s.var.filter(|_| s.continuous) else { return };
        self.var(var, false);
        self.current = None;
        self.remaining = 0.;
        self.set_output(var, false);
    }

    pub fn handle_sound_condition(&mut self, key: &str, condition: bool) {
        if condition && self.current.is_none_or(|c| c != key) {
            self.enqueue_sound(key);
        } else if !condition {
            self.dequeue_sound(key);
        }
    }

    pub fn set_volume(&mut self, v: Volume) {
        self.io.borrow_mut().var("L:A32NX_FWS_AUDIO_VOLUME", v as u8 as f64);
    }

    fn play_sound(&mut self, key: &'static str) {
        let Some(s) = aural(key) else { return };
        if let Some(var) = s.var {
            self.var(var, true);
            self.set_output(var, true);
        } else if let Some(ev) = s.wwise {
            self.io.borrow_mut().call("PLAY_INSTRUMENT_SOUND", serde_json::json!([ev]).to_string());
        }
        self.current = Some(key);
        self.remaining = if s.continuous { f64::INFINITY } else { s.length.unwrap_or(0.) };
        self.queue.retain(|k| *k != key);
        if let Some(pause) = s.periodic_with_pause.filter(|_| !self.stopped.contains(&s.key)) {
            self.repeat = Some((s.key, pause));
        }
    }

    fn select_and_play(&mut self, startup_completed: bool, audio_lost: bool) {
        if !startup_completed || audio_lost {
            return;
        }
        let mut selected: Option<&'static Aural> = None;
        for k in &self.queue {
            let s = aural(k).expect("aural");
            if selected.is_none_or(|sel| s.kind > sel.kind || (s.kind == sel.kind && s.priority > sel.priority)) {
                selected = Some(s);
            }
        }
        if let Some(s) = selected {
            self.play_sound(s.key);
            return;
        }
        if self.single_chimes_pending > 0 {
            self.play_sound("singleChime");
            self.single_chimes_pending -= 1;
        }
    }

    pub fn on_update(&mut self, dt_ms: f64, startup_completed: bool, audio_lost: bool) {
        if audio_lost {
            while self.current.is_some() {
                let before = self.current;
                self.stop_current_sound();
                if self.current == before {
                    break;
                }
            }
            return;
        }
        self.repeat_periodic(dt_ms);
        if self.current.is_some() && self.remaining > 0. {
            if self.remaining - dt_ms / 1000. > 0. {
                self.remaining -= dt_ms / 1000.;
            } else {
                let s = aural(self.current.unwrap()).expect("aural");
                if let Some(var) = s.var {
                    self.var(var, false);
                    self.set_output(var, false);
                }
                self.current = None;
                self.remaining = 0.;
            }
            let cur_continuous = self.current.and_then(aural).filter(|c| c.continuous);
            let interrupt = cur_continuous.is_some_and(|c| self.queue.iter().filter_map(|k| aural(k)).any(|s| s.kind > c.kind));
            if interrupt {
                if let Some(c) = cur_continuous {
                    self.stop_current_sound();
                    self.enqueue_sound(c.key);
                }
            }
        } else {
            self.select_and_play(startup_completed, audio_lost);
        }
    }

    #[cfg(test)]
    pub fn is_waiting(&self, key: &str) -> bool {
        self.queue.contains(&key)
    }

    fn set_output(&mut self, var: &str, value: bool) {
        if var == KEEP_MAX_REVERSE {
            self.keep_max_reverse = value;
        }
    }

    pub fn keep_max_reverse_played(&self) -> bool {
        self.keep_max_reverse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs for `seconds` and gives the times at which "RETARD" was played.
    fn listen(s: &mut Sound, io: &Shared, seconds: f64) -> Vec<f64> {
        let mut heard = Vec::new();
        for k in 0..(seconds / 0.05) as usize {
            io.borrow_mut().out.clear();
            s.on_update(50., true, false);
            if io.borrow().out.iter().any(|e| format!("{e:?}").contains("new_retard")) {
                heard.push(k as f64 * 0.05);
            }
        }
        heard
    }

    #[test]
    fn retard_repeats_until_it_is_stopped() {
        let io = Shared::default();
        let mut s = Sound::new(io.clone());
        s.enqueue_sound("retard");
        let heard = listen(&mut s, &io, 5.5);
        assert!((4..=6).contains(&heard.len()), "{heard:?}");
        assert!(heard.windows(2).all(|w| (1.05..1.35).contains(&(w[1] - w[0]))), "{heard:?}");
        s.stop_repeating("retard");
        assert!(listen(&mut s, &io, 5.).len() <= 1);
        assert_eq!(listen(&mut s, &io, 5.).len(), 0);
    }

    #[test]
    fn retard_with_the_levers_already_at_idle_is_heard_once() {
        let io = Shared::default();
        let mut s = Sound::new(io.clone());
        s.enqueue_sound("alt_10");
        s.on_update(50., true, false);
        s.enqueue_sound("retard");
        s.stop_repeating("retard");
        assert_eq!(listen(&mut s, &io, 6.).len(), 1);
        s.enqueue_sound("retard");
        assert!(listen(&mut s, &io, 6.).len() > 3, "the next landing repeats again");
    }

    #[test]
    fn other_callouts_play_once() {
        let io = Shared::default();
        let mut s = Sound::new(io.clone());
        s.enqueue_sound("alt_50");
        listen(&mut s, &io, 3.);
        assert!(s.repeat.is_none() && s.queue.is_empty() && s.current.is_none());
    }
}
