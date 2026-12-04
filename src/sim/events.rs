//! Sound cues raised by the simulation.
//!
//! The sim knows nothing about audio hardware: it only queues a
//! [`SoundEvent`] when something audible happens (food lands, a water change
//! starts, an aerator lets go of a bubble...). The front end drains the queue
//! once a frame with [`World::drain_sound_events`] and decides what, if
//! anything, to play. The queue is capped so a long offline catch-up, or a
//! headless test that never drains it, can't grow it without bound.

use crate::sim::World;

/// Most events held between drains; later ones are dropped.
pub const MAX_PENDING_SOUND_EVENTS: usize = 32;

/// Something that happened in the tank that could make a sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoundEvent {
    /// Food hit the water (`f`).
    FoodDrop,
    /// A partial water change (`w`).
    WaterChange,
    /// Overgrown plants were trimmed (`t`).
    Trim,
    /// Dead fish were netted out (`c`).
    Net,
    /// Sick fish were given medicine (`m`).
    Medicine,
    /// A pair laid a clutch of eggs.
    Breeding,
    /// Fry were born or hatched.
    Hatch,
    /// An aerator released a bubble. `depth` is how far down the tank it
    /// started, `0.0` at the surface to `1.0` at the floor.
    AeratorBubble { depth: f32 },
}

impl World {
    /// Queue a sound cue for the front end.
    pub(crate) fn emit_sound(&mut self, event: SoundEvent) {
        if self.sound_events.len() < MAX_PENDING_SOUND_EVENTS {
            self.sound_events.push(event);
        }
    }

    /// Take every sound cue queued since the last call.
    pub fn drain_sound_events(&mut self) -> Vec<SoundEvent> {
        std::mem::take(&mut self.sound_events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::FoodKind;

    #[test]
    fn care_actions_queue_sounds() {
        let mut world = World::with_seed(80, 24, 1);
        world.drain_sound_events();
        world.feed(FoodKind::Flakes);
        world.water_change();
        let events = world.drain_sound_events();
        assert!(events.contains(&SoundEvent::FoodDrop), "{events:?}");
        assert!(events.contains(&SoundEvent::WaterChange), "{events:?}");
        assert!(world.drain_sound_events().is_empty(), "drain empties it");
    }

    #[test]
    fn queue_is_capped_when_never_drained() {
        let mut world = World::with_seed(80, 24, 2);
        for _ in 0..(MAX_PENDING_SOUND_EVENTS * 3) {
            world.water_change();
        }
        assert_eq!(world.drain_sound_events().len(), MAX_PENDING_SOUND_EVENTS);
    }

    #[test]
    fn aerators_bubble_audibly() {
        let mut world = World::with_seed(120, 30, 3);
        world.decorations.clear();
        world.place_decoration("air_stone", 40).expect("air stone");
        world.drain_sound_events();
        let mut bubbles = 0;
        for _ in 0..200 {
            world.step();
            bubbles += world
                .drain_sound_events()
                .iter()
                .filter(|e| matches!(e, SoundEvent::AeratorBubble { depth } if (0.0..=1.0).contains(depth)))
                .count();
        }
        assert!(bubbles > 0, "20 seconds of an air stone made no bubbles");
    }
}
