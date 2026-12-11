//! Paces bulk data (album-art chunks, Quick actions icons): one message in
//! flight at a time, the next only after the device acks it. Everything else
//! goes out immediately.
//!
//! Bursting kilobytes at 1 Mbaud overflows the ESP32's UART buffer while LVGL
//! is busy drawing, so bulk data is flow-controlled.

use std::collections::VecDeque;

use crate::protocol::HostMessage;

pub const ACK_TIMEOUT_MS: u64 = 1_500;
pub const MAX_RESTARTS: u32 = 3;

/// What a transfer is for; a newer transfer for the same slot replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Art,
    Icon(u8),
    Photo,
}

/// Identifies the message a device ack refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckKey {
    Art { id: u32, ofs: u32 },
    Icon { index: u8, id: u32 },
    Photo { id: u32, ofs: u32 },
}

fn slot_of(message: &HostMessage) -> Option<Slot> {
    match message {
        HostMessage::Art { .. } => Some(Slot::Art),
        HostMessage::QaIcon { index, .. } => Some(Slot::Icon(*index)),
        HostMessage::SaverPhoto { .. } => Some(Slot::Photo),
        _ => None,
    }
}

fn key_of(message: &HostMessage) -> Option<AckKey> {
    match message {
        HostMessage::Art { id, ofs, .. } => Some(AckKey::Art { id: *id, ofs: *ofs }),
        HostMessage::QaIcon { index, id, .. } => Some(AckKey::Icon {
            index: *index,
            id: *id,
        }),
        HostMessage::SaverPhoto { id, ofs, .. } => Some(AckKey::Photo { id: *id, ofs: *ofs }),
        _ => None,
    }
}

struct Transfer {
    slot: Slot,
    messages: Vec<HostMessage>,
    next: usize,
    restarts: u32,
}

#[derive(Default)]
pub struct Outbox {
    queue: VecDeque<Transfer>,
    in_flight: Option<(AckKey, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Restarted(Slot),
    GaveUp(Slot),
}

impl Outbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue messages; returns what can be sent right now.
    pub fn push(&mut self, messages: Vec<HostMessage>, now_ms: u64) -> Vec<HostMessage> {
        let mut now = Vec::new();
        let mut groups: Vec<(Slot, Vec<HostMessage>)> = Vec::new();
        for message in messages {
            match slot_of(&message) {
                None => now.push(message),
                Some(slot) => match groups.last_mut() {
                    Some((last, group)) if *last == slot => group.push(message),
                    _ => groups.push((slot, vec![message])),
                },
            }
        }
        for (slot, group) in groups {
            if let Some(position) = self.queue.iter().position(|t| t.slot == slot) {
                if position == 0 {
                    self.in_flight = None;
                }
                self.queue.remove(position);
            }
            self.queue.push_back(Transfer {
                slot,
                messages: group,
                next: 0,
                restarts: 0,
            });
        }
        now.extend(self.next_message(now_ms));
        now
    }

    pub fn ack(
        &mut self,
        key: AckKey,
        ok: bool,
        now_ms: u64,
    ) -> (Vec<HostMessage>, Option<Notice>) {
        match self.in_flight {
            Some((expected, _)) if expected == key => {}
            _ => return (Vec::new(), None),
        }
        self.in_flight = None;
        if !ok {
            return self.restart(now_ms);
        }
        if self
            .queue
            .front()
            .is_some_and(|t| t.next >= t.messages.len())
        {
            self.queue.pop_front();
        }
        (self.next_message(now_ms).into_iter().collect(), None)
    }

    pub fn tick(&mut self, now_ms: u64) -> (Vec<HostMessage>, Option<Notice>) {
        match self.in_flight {
            Some((_, sent_at)) if now_ms.saturating_sub(sent_at) >= ACK_TIMEOUT_MS => {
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
        self.in_flight = None;
        let Some(front) = self.queue.front_mut() else {
            return (Vec::new(), None);
        };
        let slot = front.slot;
        if front.restarts >= MAX_RESTARTS {
            self.queue.pop_front();
            let next = self.next_message(now_ms).into_iter().collect();
            return (next, Some(Notice::GaveUp(slot)));
        }
        front.restarts += 1;
        front.next = 0;
        (
            self.next_message(now_ms).into_iter().collect(),
            Some(Notice::Restarted(slot)),
        )
    }

    fn next_message(&mut self, now_ms: u64) -> Option<HostMessage> {
        if self.in_flight.is_some() {
            return None;
        }
        let front = self.queue.front_mut()?;
        let message = front.messages.get(front.next)?.clone();
        front.next += 1;
        self.in_flight = key_of(&message).map(|key| (key, now_ms));
        Some(message)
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

    fn art(id: u32, ofs: u32) -> AckKey {
        AckKey::Art { id, ofs }
    }

    fn image(id: u32) -> Vec<HostMessage> {
        vec![chunk(id, 0), chunk(id, 3), chunk(id, 6)]
    }

    fn icon(index: u8, id: u32) -> HostMessage {
        HostMessage::QaIcon {
            index,
            id,
            d: String::new(),
        }
    }

    #[test]
    fn non_bulk_goes_straight_through() {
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
        assert_eq!(
            outbox.push(vec![HostMessage::Ping], 1),
            vec![HostMessage::Ping]
        );
        assert_eq!(outbox.ack(art(1, 0), true, 2).0, vec![chunk(1, 3)]);
        assert!(
            outbox.ack(art(1, 0), true, 3).0.is_empty(),
            "stale ack ignored"
        );
        assert_eq!(outbox.ack(art(1, 3), true, 4).0, vec![chunk(1, 6)]);
        assert!(outbox.ack(art(1, 6), true, 5).0.is_empty());
    }

    #[test]
    fn newer_image_replaces_the_one_in_progress() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        assert_eq!(outbox.push(image(2), 1), vec![chunk(2, 0)]);
        assert!(outbox.ack(art(1, 0), true, 2).0.is_empty());
        assert_eq!(outbox.ack(art(2, 0), true, 3).0, vec![chunk(2, 3)]);
    }

    #[test]
    fn icons_queue_behind_art_and_each_other() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        assert!(outbox.push(vec![icon(0, 7), icon(1, 8)], 1).is_empty());
        outbox.ack(art(1, 0), true, 2);
        outbox.ack(art(1, 3), true, 3);
        assert_eq!(outbox.ack(art(1, 6), true, 4).0, vec![icon(0, 7)]);
        assert_eq!(
            outbox.ack(AckKey::Icon { index: 0, id: 7 }, true, 5).0,
            vec![icon(1, 8)]
        );
        assert!(
            outbox
                .ack(AckKey::Icon { index: 1, id: 8 }, true, 6)
                .0
                .is_empty()
        );
    }

    #[test]
    fn a_newer_icon_for_the_same_button_replaces_the_queued_one() {
        let mut outbox = Outbox::new();
        outbox.push(vec![icon(0, 1)], 0);
        outbox.push(vec![icon(1, 2)], 0);
        outbox.push(vec![icon(1, 3)], 0);
        assert_eq!(
            outbox.ack(AckKey::Icon { index: 0, id: 1 }, true, 1).0,
            vec![icon(1, 3)]
        );
    }

    #[test]
    fn rejected_message_restarts_its_transfer() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        outbox.ack(art(1, 0), true, 1);
        assert_eq!(
            outbox.ack(art(1, 3), false, 2),
            (vec![chunk(1, 0)], Some(Notice::Restarted(Slot::Art)))
        );
    }

    #[test]
    fn timeout_restarts_then_gives_up_and_moves_on() {
        let mut outbox = Outbox::new();
        outbox.push(image(1), 0);
        outbox.push(vec![icon(2, 9)], 0);
        let mut now = 0;
        for _ in 0..MAX_RESTARTS {
            assert_eq!(outbox.tick(now + ACK_TIMEOUT_MS - 1), (vec![], None));
            now += ACK_TIMEOUT_MS;
            assert_eq!(
                outbox.tick(now),
                (vec![chunk(1, 0)], Some(Notice::Restarted(Slot::Art)))
            );
        }
        now += ACK_TIMEOUT_MS;
        assert_eq!(
            outbox.tick(now),
            (vec![icon(2, 9)], Some(Notice::GaveUp(Slot::Art)))
        );
    }
}
