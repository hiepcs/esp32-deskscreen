//! Paces album-art chunks: one in flight at a time, the next only after the
//! device's `np.art_ack`. Everything else goes out immediately.
//!
//! Bursting ~25 KB at 1 Mbaud overflows the ESP32's UART buffer while LVGL is
//! busy drawing, so art is flow-controlled.

use std::collections::VecDeque;

use crate::protocol::HostMessage;

pub const ACK_TIMEOUT_MS: u64 = 1_500;
pub const MAX_RESTARTS: u32 = 3;

#[derive(Default)]
pub struct Outbox {
    art: VecDeque<HostMessage>,
    /// Every chunk of the current image, to restart from the top.
    image: Vec<HostMessage>,
    in_flight: Option<InFlight>,
    restarts: u32,
}

struct InFlight {
    id: u32,
    ofs: u32,
    sent_at_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Restarted { id: u32 },
    GaveUp { id: u32 },
}

impl Outbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue messages; returns what can be sent right now.
    pub fn push(&mut self, messages: Vec<HostMessage>, now_ms: u64) -> Vec<HostMessage> {
        let mut now = Vec::new();
        let mut new_image = Vec::new();
        for message in messages {
            match message {
                HostMessage::Art { .. } => new_image.push(message),
                other => now.push(other),
            }
        }
        if !new_image.is_empty() {
            // A newer image replaces whatever was still being sent.
            self.image = new_image.clone();
            self.art = new_image.into();
            self.in_flight = None;
            self.restarts = 0;
        }
        now.extend(self.next_chunk(now_ms));
        now
    }

    pub fn ack(&mut self, id: u32, ofs: u32, ok: bool, now_ms: u64) -> Vec<HostMessage> {
        match &self.in_flight {
            Some(flight) if flight.id == id && flight.ofs == ofs => {}
            _ => return Vec::new(),
        }
        self.in_flight = None;
        if !ok {
            return self.restart(now_ms).0;
        }
        self.next_chunk(now_ms).into_iter().collect()
    }

    pub fn tick(&mut self, now_ms: u64) -> (Vec<HostMessage>, Option<Notice>) {
        match &self.in_flight {
            Some(flight) if now_ms.saturating_sub(flight.sent_at_ms) >= ACK_TIMEOUT_MS => {
                self.restart(now_ms)
            }
            _ => (Vec::new(), None),
        }
    }

    /// Drop everything (the device reset or went away).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn restart(&mut self, now_ms: u64) -> (Vec<HostMessage>, Option<Notice>) {
        let id = match self.image.first() {
            Some(HostMessage::Art { id, .. }) => *id,
            _ => return (Vec::new(), None),
        };
        self.in_flight = None;
        if self.restarts >= MAX_RESTARTS {
            self.art.clear();
            self.image.clear();
            return (Vec::new(), Some(Notice::GaveUp { id }));
        }
        self.restarts += 1;
        self.art = self.image.clone().into();
        (
            self.next_chunk(now_ms).into_iter().collect(),
            Some(Notice::Restarted { id }),
        )
    }

    fn next_chunk(&mut self, now_ms: u64) -> Option<HostMessage> {
        if self.in_flight.is_some() {
            return None;
        }
        let chunk = self.art.pop_front()?;
        if let HostMessage::Art { id, ofs, .. } = &chunk {
            self.in_flight = Some(InFlight {
                id: *id,
                ofs: *ofs,
                sent_at_ms: now_ms,
            });
        }
        Some(chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: u32, ofs: u32) -> HostMessage {
        HostMessage::Art {
            id,
            len: 9,
            ofs,
            d: String::new(),
        }
    }

    fn image(id: u32) -> Vec<HostMessage> {
        vec![chunk(id, 0), chunk(id, 3), chunk(id, 6)]
    }

    #[test]
    fn non_art_goes_straight_through() {
        let mut outbox = Outbox::new();
        assert_eq!(
            outbox.push(vec![HostMessage::Ping], 0),
            vec![HostMessage::Ping]
        );
    }

    #[test]
    fn art_goes_one_chunk_per_ack() {
        let mut outbox = Outbox::new();
        let mut messages = vec![HostMessage::Ping];
        messages.extend(image(1));
        assert_eq!(
            outbox.push(messages, 0),
            vec![HostMessage::Ping, chunk(1, 0)]
        );
        // Other traffic doesn't release the next chunk.
        assert_eq!(
            outbox.push(vec![HostMessage::Ping], 1),
            vec![HostMessage::Ping]
        );
        assert_eq!(outbox.ack(1, 0, true, 2), vec![chunk(1, 3)]);
        // A stale or wrong ack is ignored.
        assert!(outbox.ack(1, 0, true, 3).is_empty());
        assert_eq!(outbox.ack(1, 3, true, 4), vec![chunk(1, 6)]);
        assert!(outbox.ack(1, 6, true, 5).is_empty());
    }

    #[test]
    fn newer_image_replaces_the_one_in_progress() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        assert_eq!(outbox.push(image(2), 1), vec![chunk(2, 0)]);
        assert!(outbox.ack(1, 0, true, 2).is_empty());
        assert_eq!(outbox.ack(2, 0, true, 3), vec![chunk(2, 3)]);
    }

    #[test]
    fn rejected_chunk_restarts_the_image() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        outbox.ack(1, 0, true, 1);
        assert_eq!(outbox.ack(1, 3, false, 2), vec![chunk(1, 0)]);
    }

    #[test]
    fn timeout_restarts_then_gives_up() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        let mut now = 0;
        for _ in 0..MAX_RESTARTS {
            assert_eq!(outbox.tick(now + ACK_TIMEOUT_MS - 1), (vec![], None));
            now += ACK_TIMEOUT_MS;
            assert_eq!(
                outbox.tick(now),
                (vec![chunk(1, 0)], Some(Notice::Restarted { id: 1 }))
            );
        }
        now += ACK_TIMEOUT_MS;
        assert_eq!(outbox.tick(now), (vec![], Some(Notice::GaveUp { id: 1 })));
        assert_eq!(outbox.tick(now + ACK_TIMEOUT_MS), (vec![], None));
    }
}
