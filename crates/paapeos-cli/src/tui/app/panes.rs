//! What the interface shows beside a list: the areas of the overview, the
//! figure of a screen and its chosen thing, the search and the actions.

use super::{App, Effect, Focus, LineAction, Page, Tab, View, Wrapped};
use crate::render::{self, Line, Role, Span};
use crate::text::clean;
use crate::tui::figures::{self, Answer};
use crate::Texts;
use paapeos_client::ClientError;
use paapeos_core::model::Module;
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::ui::{Block, Screen, Target};
use paapeos_core::settings::SettingsPart;
use std::borrow::Cow;

/// Whether two words differ by one letter at most.
fn near(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut off) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else {
            off += 1;
            if off > 1 {
                return false;
            }
            if a.len() > b.len() {
                i += 1;
            } else if a.len() < b.len() {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
    }
    off + (a.len() - i) + (b.len() - j) <= 1
}

/// How many areas have a key of their own: `1` to `9`, then `0`.
pub const AREAS: usize = 10;
/// How many frames a meter takes to its new value.
const EASE: u8 = 4;
/// How many things keep what was read of them.
const BESIDE_MAX: usize = 32;
/// How many of each kind a search finds.
const FOUND: usize = 6;

/// What a view loaded.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// Its title.
    pub title: String,
    /// The list: its blocks, as lines.
    pub lines: Vec<Line>,
    /// Its answer in words.
    pub answer: Option<Answer>,
    /// Its figure.
    pub figure: Option<Figure>,
    /// The blocks the lines were drawn from, for a countdown that moves.
    pub(crate) blocks: Vec<Block>,
    /// Whether the words of an app's rows and boards were said.
    pub(crate) said: bool,
}

impl Loaded {
    /// What a screen holds; `said` gives the words for what an app sent.
    #[must_use]
    pub fn of(screen: &Screen, said: Option<&Texts>) -> Loaded {
        let blocks = &screen.blocks;
        let (first, rest) = Loaded::list_of(blocks);
        let drawn = match said {
            Some(texts) => render::blocks_said(&rest, texts),
            None => render::blocks(&rest),
        };
        let mut lines: Vec<Line> = first.into_iter().collect();
        if !lines.is_empty() && !drawn.is_empty() {
            lines.push(Line::blank());
        }
        lines.extend(drawn);
        Loaded {
            title: clean(&screen.title),
            lines,
            answer: Answer::of(blocks),
            figure: figures::of(blocks),
            blocks: screen.blocks.clone(),
            said: said.is_some(),
        }
    }

    /// The blocks of the list: all but the answer, which is drawn over it,
    /// and what the answer has no place for, as a line.
    pub(super) fn list_of(blocks: &[Block]) -> (Option<Line>, Vec<Block>) {
        let mut rest = blocks.to_vec();
        let Some(at) = rest
            .iter()
            .position(|one| matches!(one, Block::Hero { .. }))
        else {
            return (None, rest);
        };
        let Block::Hero { facts, .. } = rest.remove(at) else {
            return (None, rest);
        };
        let mut line = Line::default();
        for (nth, fact) in facts.iter().skip(1).enumerate() {
            if nth > 0 {
                line.spans.push(Span::new(" · ", Role::Muted));
            }
            line.spans.push(Span::new(clean(&fact.value), Role::Strong));
            let label = format!(" {}", clean(&fact.label));
            line.spans.push(Span::new(label, Role::Muted));
        }
        ((facts.len() > 1).then_some(line), rest)
    }
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// A tab, as an index of [`App::tabs`].
    Tab(usize),
    /// A thing of the figure of a tab.
    Thing {
        /// Its name.
        name: String,
        /// The tab that shows it.
        tab: usize,
        /// Where it leads.
        target: Target,
    },
    /// Something the open screen may do.
    Act {
        /// What it says.
        label: String,
        /// What it does.
        action: LineAction,
    },
}

/// A list opened over the screen, with one of its rows chosen.
#[derive(Debug, Clone, Default)]
pub struct Search {
    /// What was typed.
    pub text: String,
    /// The chosen row of what was found.
    pub at: usize,
}

/// A number on its way from one reading to the next.
fn between(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// `to` with its measures `t` of the way from those of `from`; as it is when
/// they are not of the same things.
fn eased(from: &Figure, to: &Figure, t: f64) -> Figure {
    let mut out = to.clone();
    match (from, &mut out) {
        (Figure::Gauges { things: was, .. }, Figure::Gauges { things, .. })
            if was.len() == things.len() =>
        {
            for (was, thing) in was.iter().zip(things) {
                for (was, value) in was.values.iter().zip(&mut thing.values) {
                    if let (Some(was), Some(value)) = (was, value) {
                        value.percent = between(was.percent, value.percent, t);
                    }
                }
            }
        }
        (
            Figure::Load {
                percent: Some(was), ..
            },
            Figure::Load {
                percent: Some(percent),
                ..
            },
        ) => *percent = between(*was, *percent, t),
        (Figure::Tasks { tasks: was, .. }, Figure::Tasks { tasks, .. })
            if was.len() == tasks.len() =>
        {
            for (was, task) in was.iter().zip(tasks) {
                task.share = between(was.share, task.share, t);
            }
        }
        (
            Figure::Playing {
                position: was_at,
                arriving: was,
                ..
            },
            Figure::Playing {
                position, arriving, ..
            },
        ) => {
            if let (Some(was), Some(position)) = (was_at, position) {
                *position = between(*was, *position, t);
            }
            if was.len() == arriving.len() {
                for (was, one) in was.iter().zip(arriving) {
                    one.share = between(was.share, one.share, t);
                }
            }
        }
        (Figure::Store { pools: was, .. }, Figure::Store { pools, .. })
            if was.len() == pools.len() =>
        {
            for (was, pool) in was.iter().zip(pools) {
                for (was, part) in was.parts.iter().zip(&mut pool.parts) {
                    // Between two sizes, so the cast cannot truncate.
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        clippy::cast_precision_loss
                    )]
                    let bytes = between(was.bytes as f64, part.bytes as f64, t) as u64;
                    part.bytes = bytes;
                }
            }
        }
        _ => {}
    }
    out
}

impl Page {
    /// Draws the lines again when a countdown on the screen moves at `now`,
    /// keeping the wrap of an opened place.
    pub(super) fn refresh_countdown(&mut self, texts: &Texts, now: u64) {
        if !self
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Countdown { .. }))
        {
            return;
        }
        let (first, rest) = Loaded::list_of(&self.blocks);
        let drawn = render::blocks_at(&rest, self.said.then_some(texts), now);
        let mut lines: Vec<Line> = first.into_iter().collect();
        if !lines.is_empty() && !drawn.is_empty() {
            lines.push(Line::blank());
        }
        lines.extend(drawn);
        if let Some(wrapped) = &self.wrapped {
            let columns = wrapped.columns;
            let (rows, how) = Wrapped::new(lines, columns);
            self.lines = rows;
            self.wrapped = Some(how);
        } else {
            self.lines = lines;
        }
    }

    /// Its figure as it is drawn now: on its way to the last reading, or at
    /// it.
    #[must_use]
    pub fn drawn(&self) -> Option<Cow<'_, Figure>> {
        let figure = self.figure.as_ref()?;
        Some(match &self.before {
            Some((before, step)) => {
                Cow::Owned(eased(before, figure, f64::from(*step) / f64::from(EASE)))
            }
            None => Cow::Borrowed(figure),
        })
    }

    /// Takes a new reading; the measures move to it when `motion` is on.
    pub(super) fn take(&mut self, loaded: Loaded, motion: bool) {
        self.before = match (&self.figure, &loaded.figure) {
            (Some(before), Some(after)) if motion && eased(before, after, 0.0) != *after => {
                Some((before.clone(), 1))
            }
            _ => None,
        };
        self.title = loaded.title;
        self.lines = loaded.lines;
        self.answer = loaded.answer;
        self.figure = loaded.figure;
        self.blocks = loaded.blocks;
        self.said = loaded.said;
    }
}

impl App {
    /// Whether something is open over the screen. Pixels cannot be drawn
    /// over, so the picture goes meanwhile.
    #[must_use]
    pub fn covered(&self) -> bool {
        self.help
            || self.failure
            || self.search.is_some()
            || self.acting.is_some()
            || self.choosing_theme.is_some()
            || self.dialog.is_some()
            || self.asking.is_some()
    }

    /// Whether a meter is on its way to a new value.
    #[must_use]
    pub fn moving(&self) -> bool {
        self.pages.values().any(|page| page.before.is_some())
    }

    /// One frame of what moves.
    pub(super) fn step(&mut self) {
        for page in self.pages.values_mut() {
            page.before = page
                .before
                .take()
                .filter(|(_, step)| step + 1 < EASE)
                .map(|(before, step)| (before, step + 1));
        }
    }

    /// The overview, where the areas are.
    #[must_use]
    pub fn on_overview(&self) -> bool {
        self.view() == View::Module(Module::Overview)
    }

    /// The tabs in the order of the home's groups, once the server said it.
    #[must_use]
    pub fn ordered(&self) -> &[usize] {
        &self.order
    }

    /// The areas of the overview, as indices of [`App::tabs`]: the first
    /// tabs that have a figure.
    #[must_use]
    pub fn areas(&self) -> Vec<usize> {
        let drawn = |index: &&usize| {
            let page = self.pages.get(&self.tabs[**index].view());
            page.is_some_and(|page| page.figure.is_some())
        };
        self.order
            .iter()
            .filter(drawn)
            .take(AREAS)
            .copied()
            .collect()
    }

    /// The tab a digit opens: an area; without any, the first tabs.
    fn numbered(&self, digit: char) -> Option<usize> {
        let digit = usize::try_from(digit.to_digit(10)?).ok()?;
        let nth = if digit == 0 { AREAS } else { digit } - 1;
        let areas = self.areas();
        if areas.is_empty() {
            self.order.get(nth).copied()
        } else {
            areas.get(nth).copied()
        }
    }

    pub(super) fn open_number(&mut self, digit: char) -> Vec<Effect> {
        match self.numbered(digit) {
            Some(index) => self.select(index),
            None => Vec::new(),
        }
    }

    /// Asks once for the screens the overview has not read; with `again`,
    /// for those of its areas too.
    pub(super) fn glances(&mut self, again: bool) -> Vec<Effect> {
        let mut effects = Vec::new();
        for index in self.order.clone() {
            let tab = self.tabs[index];
            // What lists everything has no figure of its own.
            let plain = matches!(
                tab,
                Tab::Studio
                    | Tab::Settings
                    | Tab::App(_)
                    | Tab::Module(Module::Overview | Module::Apps | Module::Services)
            );
            let view = tab.view();
            let known = self.pages.get(&view);
            let wanted = match known {
                None => !again,
                Some(page) => again && page.figure.is_some(),
            };
            if !plain && wanted && !self.loading.contains(&view) {
                self.loading.push(view);
                effects.push(Effect::Glance(view));
            }
        }
        effects
    }

    /// Whether the arrows move in the list: it has the focus, or there is
    /// nothing else to move in.
    #[must_use]
    pub fn listing(&self) -> bool {
        if self.focus == Focus::Panel || self.editing_filter || !self.filter.is_empty() {
            return true;
        }
        if self.on_overview() {
            self.areas().is_empty()
        } else {
            self.page().is_none_or(|page| page.figure.is_none())
        }
    }

    /// The things of the figure shown, each with where it leads.
    fn things(&self) -> Vec<(String, Option<Target>)> {
        self.page()
            .and_then(|page| page.figure.as_ref())
            .map(figures::things)
            .unwrap_or_default()
    }

    /// Which thing of the figure is chosen: the person's choice, or the
    /// first that is not in order.
    #[must_use]
    pub fn chosen_thing(&self) -> Option<usize> {
        let figure = self.page()?.figure.as_ref()?;
        let last = figures::things(figure).len().checked_sub(1)?;
        let first = || figures::first_choice(figure);
        Some(self.thing.unwrap_or_else(first).min(last))
    }

    /// The chosen thing: its name, and what was read of it.
    #[must_use]
    pub fn beside(&self) -> Option<(String, &Page)> {
        let (name, target) = self.things().swap_remove(self.chosen_thing()?);
        let target = target?;
        let (_, page) = self.besides.iter().find(|(known, _)| *known == target)?;
        page.loaded_at.map(|_| (name, page))
    }

    /// Asks for the screen of the chosen thing, once for each reading of
    /// the figure.
    pub(super) fn ask_beside(&mut self) -> Vec<Effect> {
        if self.on_overview() || self.listing() {
            return Vec::new();
        }
        let chosen = self.chosen_thing();
        let target = chosen.and_then(|at| self.things().swap_remove(at).1);
        let Some(target) = target.filter(Self::leads) else {
            return Vec::new();
        };
        let read = self.page().and_then(|page| page.loaded_at);
        if self.asked == Some((target.clone(), read)) {
            return Vec::new();
        }
        self.asked = Some((target.clone(), read));
        if self.besides.iter().all(|(known, _)| *known != target) {
            if self.besides.len() >= BESIDE_MAX {
                self.besides.remove(0);
            }
            self.besides.push((target.clone(), Page::default()));
        }
        vec![Effect::Beside(target)]
    }

    /// Whether a target has a screen that can be opened beside a figure.
    fn leads(target: &Target) -> bool {
        !matches!(
            target,
            Target::Unknown
                | Target::Module { .. }
                | Target::Task { .. }
                | Target::TaskForm
                | Target::EnrolmentForm
        )
    }

    /// Keeps the screen of a thing; one that failed is only not there.
    pub(super) fn beside_arrived(&mut self, target: &Target, result: Result<Screen, ClientError>) {
        let Ok(screen) = result else { return };
        let loaded = Loaded::of(&screen, Some(&self.texts));
        if let Some((_, page)) = self.besides.iter_mut().find(|(known, _)| known == target) {
            page.take(loaded, false);
            page.loaded_at = Some(std::time::Instant::now());
        }
    }

    /// Opens where a thing leads.
    fn follow(&mut self, target: Target) -> Vec<Effect> {
        match target {
            Target::Module { module } => {
                let tab = Tab::of(module);
                let index = self.tabs.iter().position(|one| *one == tab);
                index.map_or_else(Vec::new, |index| self.select(index))
            }
            Target::Task { task } => self.open_detail(View::Task(task)),
            target if Self::leads(&target) => self.go_to(target),
            _ => Vec::new(),
        }
    }

    /// Moves among the areas, or among the things of a figure.
    pub(super) fn choose(&mut self, by: isize) {
        let (at, count) = if self.on_overview() {
            (self.area, self.areas().len())
        } else {
            (self.chosen_thing(), self.things().len())
        };
        let Some(last) = count.checked_sub(1) else {
            self.focus = Focus::Panel;
            return;
        };
        let to = match at {
            Some(at) => at.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        if self.on_overview() {
            self.area = Some(to);
        } else {
            self.thing = Some(to);
        }
    }

    /// `[` and `]`: the thing before or after the chosen one; on a screen
    /// that has none, the tab before or after the open one.
    pub(super) fn next(&mut self, forward: bool) -> Vec<Effect> {
        if self.on_overview() || self.things().is_empty() {
            return self.step_tab(forward);
        }
        self.focus = Focus::Figure;
        self.choose(if forward { 1 } else { -1 });
        Vec::new()
    }

    /// Enter in a figure: the chosen area or thing, or the list.
    pub(super) fn enter_figure(&mut self) -> Vec<Effect> {
        if self.on_overview() {
            let area = self.area.and_then(|at| self.areas().get(at).copied());
            if let Some(index) = area {
                return self.select(index);
            }
        } else if let Some(at) = self.chosen_thing() {
            if let Some(target) = self.things().swap_remove(at).1 {
                return self.follow(target);
            }
        }
        self.focus = Focus::Panel;
        Vec::new()
    }

    /// Up one level from a tab: from its list to its figure, then to the
    /// overview. `None` when there is nothing above.
    pub(super) fn up(&mut self) -> Option<Vec<Effect>> {
        if self.focus == Focus::Panel {
            self.focus = Focus::Figure;
            if !self.listing() {
                return Some(Vec::new());
            }
        }
        if self.on_overview() {
            return None;
        }
        let overview = Tab::Module(Module::Overview);
        let index = self.tabs.iter().position(|tab| *tab == overview)?;
        Some(self.select(index))
    }

    /// What the open screen may do: the actions of the chosen thing, then
    /// its own, each with the words of its line.
    #[must_use]
    pub fn actions(&self) -> Vec<(String, LineAction)> {
        let beside = self.beside().map(|(_, page)| &page.lines[..]);
        let own = self.page().map(|page| &page.lines[..]);
        let mut out: Vec<(String, LineAction)> = Vec::new();
        for line in beside.into_iter().chain(own).flatten() {
            if let Some(action @ (LineAction::Restart { .. } | LineAction::Call { .. })) =
                &line.action
            {
                let words = line.plain();
                let words: Vec<&str> = words.split_whitespace().collect();
                if out.iter().all(|(_, known)| known != action) {
                    out.push((words.join(" "), action.clone()));
                }
            }
        }
        out
    }

    /// What a search shows: the groups of the home before anything is
    /// typed, then what holds the text among the tabs, the settings, the
    /// things of the figures and the actions of the open screen. A word of
    /// six letters or more with one letter off still finds it.
    #[must_use]
    pub fn found(&self) -> Vec<Found> {
        let Some(search) = &self.search else {
            return Vec::new();
        };
        let needle = search.text.trim().to_lowercase();
        if needle.is_empty() {
            return self.order.iter().copied().map(Found::Tab).collect();
        }
        let words: Vec<&str> = needle.split_whitespace().collect();
        let holds = |text: &str, loose: bool| {
            let text = text.to_lowercase();
            if text.contains(&needle) {
                return true;
            }
            if !loose {
                return false;
            }
            let tokens: Vec<&str> = text
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= 6)
                .collect();
            if words.is_empty() {
                return false;
            }
            words
                .iter()
                .all(|word| tokens.iter().any(|token| near(word, token)))
        };
        let pick = |loose: bool| -> Vec<Found> {
            let tabs = self.order.iter().copied();
            let tabs = tabs.filter(|tab| {
                holds(&self.tab_name(*tab), loose) || holds(self.tabs[*tab].slug(), loose)
            });
            let mut out: Vec<Found> = tabs.take(FOUND).map(Found::Tab).collect();
            if let Some(tab) = self
                .order
                .iter()
                .copied()
                .find(|tab| self.tabs[*tab] == Tab::Settings)
            {
                let parts = SettingsPart::ALL.into_iter().filter_map(|part| {
                    let name = self.texts.t(&format!("settings.part.{}", part.slug()));
                    (holds(&name, loose) || holds(part.slug(), loose)).then_some(Found::Thing {
                        name,
                        tab,
                        target: Target::Settings { part, item: None },
                    })
                });
                out.extend(parts.take(FOUND));
            }
            let things = self.order.iter().flat_map(|tab| {
                let page = self.pages.get(&self.tabs[*tab].view());
                let figure = page.and_then(|page| page.figure.as_ref());
                let things = figure.map(figures::things).unwrap_or_default();
                things.into_iter().filter_map(move |(name, target)| {
                    Some(Found::Thing {
                        name,
                        tab: *tab,
                        target: target?,
                    })
                })
            });
            let named =
                |found: &Found| matches!(found, Found::Thing { name, .. } if holds(name, loose));
            out.extend(things.filter(named).take(FOUND));
            let actions = self
                .actions()
                .into_iter()
                .filter(|(label, _)| holds(label, loose));
            out.extend(
                actions
                    .take(FOUND)
                    .map(|(label, action)| Found::Act { label, action }),
            );
            out
        };
        let exact = pick(false);
        if exact.is_empty() {
            pick(true)
        } else {
            exact
        }
    }

    /// Opens what a search found.
    pub(super) fn open_found(&mut self, found: Found) -> Vec<Effect> {
        match found {
            Found::Tab(index) => self.select(index),
            Found::Thing { target, .. } => self.follow(target),
            Found::Act { action, .. } => self.act(action),
        }
    }
}
