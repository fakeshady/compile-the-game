//! What the residents want. Progress lives in the heap, one word per quest, so it can be read
//! in the memory viewer and outlives any one heir.

use serde::Deserialize;

use crate::content::{Content, ItemDef, MAX_LINE};
use crate::heap::{Addr, FLAGS, Slot};
use crate::world::{Kind, World, slot_name};

#[derive(Clone, Debug, Deserialize)]
pub struct QuestDef {
    /// Actor id.
    pub giver: String,
    pub title: String,
    pub offer: String,
    pub goal: Goal,
    /// What the journal says once the goal is met.
    pub back: String,
    pub thanks: String,
    pub reward: Reward,
    /// The giver goes to live beside this actor afterwards.
    #[serde(default)]
    pub moves_to: Option<String>,
}

/// The last string of each is the journal's hint.
#[derive(Clone, Debug, Deserialize)]
pub enum Goal {
    /// People to see, in order: actor id, hint, what they say.
    Talk(Vec<(String, String, String)>),
    /// Hand over one of these.
    Give(String, String),
    /// None of this enemy may be left anywhere.
    Clear(String, String),
    /// This many of the hero's pointers belong to other people.
    Leaks(u8, String),
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub enum Reward {
    Gold(i16),
    /// Written through the pointer, so it may well improve somebody else.
    Train(Slot, i16),
}

/// Flag values. Between them, a flag of `n` means `n - 1` people have been seen.
const UNKNOWN: u16 = 0;
const DONE: u16 = 0x00FF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unknown,
    Active,
    /// Go back to whoever asked.
    Ready,
    Done,
    /// Somebody it needs is dead.
    Lapsed,
}

fn flag(quest: usize) -> Addr {
    FLAGS.addr(quest as u16)
}

impl World {
    fn quest_flag(&self, quest: usize) -> u16 {
        self.estate.heap.read(flag(quest)).unwrap_or(UNKNOWN)
    }

    fn set_quest_flag(&mut self, quest: usize, value: u16) {
        self.estate.heap.write(flag(quest), value).expect("the flags are mapped");
    }

    fn alive(&self, id: &str) -> bool {
        let def = self.content.actor(id);
        self.entities.iter().any(|e| Some(e.def) == def && e.kind != Kind::Corpse)
    }

    /// Who has to be seen next, and what the journal and they say.
    fn quest_stop(&self, quest: usize) -> Option<&(String, String, String)> {
        let Goal::Talk(stops) = &self.content.quests[quest].goal else { return None };
        stops.get(usize::from(self.quest_flag(quest)).checked_sub(1)?)
    }

    fn goal_met(&self, quest: usize) -> bool {
        match &self.content.quests[quest].goal {
            Goal::Talk(stops) => usize::from(self.quest_flag(quest)) > stops.len(),
            Goal::Give(id, _) => self.bag().iter().any(|b| self.content.items[b.2].id() == id),
            Goal::Clear(id, _) => !self.alive(id),
            Goal::Leaks(n, _) => self.estate.leak_count(self.hero) >= *n,
        }
    }

    pub fn quest_status(&self, quest: usize) -> Status {
        match self.quest_flag(quest) {
            UNKNOWN => Status::Unknown,
            DONE => Status::Done,
            _ if !self.alive(&self.content.quests[quest].giver) => Status::Lapsed,
            _ if self.goal_met(quest) => Status::Ready,
            _ if self.quest_stop(quest).is_some_and(|s| !self.alive(&s.0)) => Status::Lapsed,
            _ => Status::Active,
        }
    }

    /// The journal's line for a quest.
    pub fn quest_hint(&self, quest: usize) -> &str {
        let def = &self.content.quests[quest];
        match (self.quest_status(quest), &def.goal) {
            (Status::Unknown, _) => "",
            (Status::Done, _) => "Done.",
            (Status::Lapsed, _) => "Somebody this needed is dead. Nobody blames you out loud.",
            (Status::Ready, _) => &def.back,
            (_, Goal::Talk(_)) => self.quest_stop(quest).map_or("", |s| &s.1),
            (_, Goal::Give(_, hint) | Goal::Clear(_, hint) | Goal::Leaks(_, hint)) => hint,
        }
    }

    /// `!` for someone with something to ask, `?` for someone a quest is waiting on.
    pub fn quest_mark(&self, who: usize) -> Option<char> {
        let id = &self.content.actors[who].id;
        let mut mark = None;
        for (n, def) in self.content.quests.iter().enumerate() {
            match self.quest_status(n) {
                Status::Ready if def.giver == *id => return Some('?'),
                Status::Active if self.quest_stop(n).is_some_and(|s| s.0 == *id) => return Some('?'),
                Status::Unknown if def.giver == *id => mark = Some('!'),
                _ => {}
            }
        }
        mark
    }

    /// If this person has quest business, that is what they talk about.
    pub(crate) fn quest_talk(&mut self, entity: usize) -> Option<String> {
        let content = self.content.clone();
        let id = &content.actors[self.entities[entity].def].id;
        for (n, quest) in content.quests.iter().enumerate() {
            match self.quest_status(n) {
                Status::Ready if quest.giver == *id => {
                    self.finish_quest(n);
                    return Some(quest.thanks.clone());
                }
                Status::Active => {
                    let Some((who, _, line)) = self.quest_stop(n).cloned() else { continue };
                    if who == *id {
                        self.set_quest_flag(n, self.quest_flag(n) + 1);
                        self.alert(format!("{}: {}", quest.title, self.quest_hint(n)));
                        return Some(line);
                    }
                }
                _ => {}
            }
        }
        // Only then do they ask for anything themselves.
        let fresh = |(n, q): &(usize, &QuestDef)| q.giver == *id && self.quest_flag(*n) == UNKNOWN;
        let (n, quest) = content.quests.iter().enumerate().find(fresh)?;
        self.set_quest_flag(n, 1);
        self.alert(format!("NEW QUEST: {}. It is in your journal.", quest.title));
        Some(quest.offer.clone())
    }

    fn finish_quest(&mut self, n: usize) {
        let content = self.content.clone();
        let quest = &content.quests[n];
        self.set_quest_flag(n, DONE);
        if let Goal::Give(id, _) = &quest.goal
            && let Some((pocket, item, _)) = self.bag().into_iter().find(|b| content.items[b.2].id() == id)
        {
            self.use_up(pocket, item);
        }
        let reward = match quest.reward {
            Reward::Gold(n) => {
                let gold = self.estate.gold(self.hero).unwrap_or(0).saturating_add(n);
                let _ = self.estate.set_gold(self.hero, gold);
                format!("+{n} gold")
            }
            Reward::Train(slot, n) => {
                let cell = self.estate.heap.ptr(self.hero, slot).unwrap_or(Addr::NULL);
                let raised = self.estate.effective(self.hero, slot).saturating_add(n);
                match self.estate.heap.set_stat(self.hero, slot, raised) {
                    Err(_) => format!("+{n} {}, delivered to address zero", slot_name(slot)),
                    Ok(()) => match self.owner_name(cell) {
                        own if own == "you" => format!("+{n} {}", slot_name(slot)),
                        owner => format!("+{n} {}, in a cell owned by {owner}", slot_name(slot)),
                    },
                }
            }
        };
        self.alert(format!("QUEST DONE: {}. {reward}.", quest.title));
        if let Some(home) = quest.moves_to.as_ref().and_then(|id| content.actor(id))
            && let Some((zone, pos)) = self.entities.iter().find(|e| e.def == home).map(|e| (e.zone, e.pos))
        {
            let at = self.free_near(zone, pos);
            let giver = content.actor(&quest.giver);
            for e in self.entities.iter_mut().filter(|e| Some(e.def) == giver) {
                (e.zone, e.pos) = (zone, at);
            }
        }
    }
}

pub(crate) fn validate(content: &Content, bad: &mut Vec<String>) {
    if content.quests.len() > usize::from(FLAGS.count) {
        bad.push("more quests than flags".into());
    }
    let resident = |id: &str| content.actor(id).is_some_and(|n| content.actors[n].talk.is_some());
    for q in &content.quests {
        let mut lines = vec![&q.title, &q.offer, &q.back, &q.thanks];
        let known = match &q.goal {
            Goal::Talk(stops) => {
                lines.extend(stops.iter().flat_map(|s| [&s.1, &s.2]));
                !stops.is_empty() && stops.iter().all(|s| resident(&s.0) && s.0 != q.giver)
            }
            Goal::Give(id, hint) => {
                lines.push(hint);
                content.item(id).is_some_and(|n| matches!(content.items[n], ItemDef::Food { .. }))
            }
            Goal::Clear(id, hint) => {
                lines.push(hint);
                content.actor(id).is_some_and(|n| content.actors[n].enemy.is_some())
            }
            Goal::Leaks(n, hint) => {
                lines.push(hint);
                *n <= 6
            }
        };
        if !known || !resident(&q.giver) || q.moves_to.as_ref().is_some_and(|id| !resident(id)) {
            bad.push(format!("quest {}: refers to somebody or something that is not there", q.title));
        }
        for line in lines {
            if line.len() > MAX_LINE || !line.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                bad.push(format!("quest {}: {} characters, limit {MAX_LINE}: {line}", q.title, line.len()));
            }
        }
        if q.title.len() > 24 {
            bad.push(format!("quest {}: title longer than 24", q.title));
        }
    }
    for a in content.actors.iter().filter(|a| a.talk.is_some()) {
        if !content.quests.iter().any(|q| q.giver == a.id) {
            bad.push(format!("{}: wants nothing, which is not allowed", a.id));
        }
    }
}
