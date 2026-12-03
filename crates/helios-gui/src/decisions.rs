//! The Decisions panel: a card for each decision of the open image that
//! waits for an answer (see `docs/module-contract.md`, "Decision nodes",
//! and `docs/gui.md`, "Decision prompts").
//!
//! A card says what the decision asks (its module's description and its
//! question), and in AI-assisted mode what the model proposes, how sure it
//! is and why. **Accept** takes the model's best option; **Correct** opens
//! the answer's form, generated from the parameters the decision module
//! declares, filled with the proposal; a decision with no proposal (human
//! mode, or a model that has not answered yet) is answered through the
//! same form. With several proposals waiting, **Accept all above** takes
//! every best option the model is at least that sure of.
//!
//! The panel holds the edit's decisions ([`Book`]), not the graph: what
//! the user asks is a request on the bus ([`AnswerDecision`],
//! `decisions.answer`), asked while the panel draws and heard after it in
//! the same pass (`Defer`); the shell's listener answers it through the
//! book on the viewport's graph, as the
//! `helios.decision.*` commands agents run do, so the render goes on once the
//! last decision on its way is answered. Cards are made again from the
//! book each frame ([`Decisions::refresh`]): an answer from anywhere (an
//! agent, a script) removes its card.
//!
//! [`Decisions::card_ui`] draws one card on its own, for the graph view
//! to show next to its node once it exists.

use std::collections::BTreeMap;

use egui::Ui;
use egui_pop::api::bus::bus_contract::PointId;
use egui_pop::api::bus::bus_contract_defer::BusDefer as _;
use egui_pop::core::input::Input;
use egui_pop::core::slider::Slider;
use egui_pop::core::tooltip::TooltipExt as _;
use egui_pop::core::ui::{Space, TextRole, Tone, UiPop as _};
use egui_pop::core::widgets;
use helios_core::{Graph, Message, ModuleKind, ParamKind, ParamSpec, Params, Value};
use helios_decision::{Book, Mode, Proposal, Status};
use helios_ui::{Action, Progress, Scroll};
use helios_values::Descriptor;

/// The panel's id.
pub const PANEL: &str = "helios.decisions";

/// The pending badge's mark in the status bar (egui-pop's `indicators`
/// collector).
pub const MARK: &str = "helios.status.decisions";

/// The confidence "Accept all above" starts at.
pub const THRESHOLD: f64 = 0.8;

/// The request a decision's answer is asked on.
pub const ANSWER: &str = "helios.decisions.answer";
/// Its listener, the shell's: the answer through the book on the
/// viewport's graph.
pub const ANSWERED_BY: &str = "helios.shell.decision";
/// The owner of the listener.
pub const BUS_OWNER: &str = "helios.decisions";

/// What the user answers in the Decisions panel: a request, asked while
/// the panel draws, heard after it.
pub struct AnswerDecision;

impl egui_pop::api::bus::bus_contract::Point for AnswerDecision {
    const ID: PointId = PointId::new(ANSWER);
    type Input = Request;
    type Value = ();
    const KIND: egui_pop::api::bus::bus_contract::PointKind =
        egui_pop::api::bus::bus_contract::PointKind::Request;
}

/// The Decisions panel's point, its contract with the application's bus:
/// declared by [`declare`].
pub const POINTS: &[egui_pop::api::bus::bus_contract::PointDecl] = &[
    egui_pop::api::bus::bus_contract::PointDecl::of::<AnswerDecision>(
        "A decision answered in the Decisions panel (accepted, corrected, all above a confidence): heard after the drawing, answered through the book on the viewport's graph",
    )
    .fail_closed(),
];

/// Declares [`POINTS`] on `bus` (once).
pub fn declare(bus: &dyn egui_pop::api::bus::bus_contract::Bus) {
    use egui_pop::api::bus::bus_contract::{self, Refused};
    for refused in bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "decisions: {refused}");
        }
    }
}

/// What the user asked of the decisions, for the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Takes one option of a proposal (0: the model's best).
    Accept { node: String, option: usize },
    /// Answers with these values: a correction of the proposal when
    /// there is one, a human answer otherwise.
    Decide { node: String, values: Params },
    /// Takes the best option of every proposal at least this sure.
    AcceptAbove { confidence: f64 },
    /// A library conflict answered: its winner kept, or the other side
    /// written again (`nodes.conflicts.resolve`).
    Conflict { id: String, keep_other: bool },
    /// Every library conflict of a group keeps its winner
    /// (`nodes.conflicts.accept`).
    ConflictGroup { group: String },
    /// Another node's decision answered (its [`Remote::key`]): sent to it
    /// as `helios.decision.answer`, which it runs under its grant.
    Remote {
        key: String,
        values: serde_json::Value,
    },
}

impl Request {
    /// Whether it is about the open image's decisions (its book), not a
    /// conflict or another node's decision.
    pub fn of_the_image(&self) -> bool {
        matches!(
            self,
            Request::Accept { .. } | Request::Decide { .. } | Request::AcceptAbove { .. }
        )
    }
}

/// A decision waiting, as its card shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub node: String,
    /// The decision module, and what it says it decides.
    pub module: String,
    pub description: String,
    /// What it is asked (an object to find, a prompt): empty for most.
    pub question: Params,
    pub mode: Mode,
    pub status: Status,
    pub proposal: Option<Proposal>,
    /// The answer's fields: the module's parameters, its question left out.
    pub answer: Vec<ParamSpec>,
    /// The values the graph holds now, which an answer form starts from
    /// when there is no proposal.
    pub current: Params,
}

impl Card {
    /// Whether it waits for a person: a proposal to accept or correct, or
    /// a decision in human mode. The others wait for the model (a person
    /// may still answer them).
    pub fn for_a_person(&self) -> bool {
        self.status == Status::Proposed || self.mode == Mode::Human
    }

    /// The model's confidence in its proposal, if it said.
    pub fn confidence(&self) -> Option<f64> {
        self.proposal.as_ref().and_then(|p| p.confidence)
    }
}

/// The questions background work, the system or a node asks
/// (notices of kind `Ask`, `crate::notices::asks`), above the image's
/// decisions: each as a note with its answers, which run their commands
/// (the asker resolves its question once answered), and a close button
/// that puts it away unanswered. Nothing when none waits.
pub fn asks_ui(ui: &mut Ui, app: &egui_pop::api::AppHandle) {
    let asks = crate::notices::asks(app);
    if asks.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    ui.section_title(crate::i18n::text(
        &ctx,
        Message::new("gui-decisions-asks", "{ $count } questions waiting")
            .with("count", asks.len()),
    ));
    for k in asks.iter().rev() {
        let n = &k.notice;
        let mut close = false;
        let r = egui_pop::core::note::Note::from_notice(n)
            .announced(false)
            .id_salt(("helios.decisions.ask", n.id.as_str()))
            .show_with(ui, |ui| {
                let name = crate::i18n::text(
                    &ctx,
                    Message::new("gui-decisions-ask-close", "Put away: { $text }")
                        .with("text", n.headline.as_str()),
                );
                close = ui
                    .add(
                        egui_pop::core::icon::Icon::Close
                            .size(egui_pop::core::icon::Size::Inline)
                            .label(&name)
                            .sense_click(),
                    )
                    .clicked();
            });
        if !k.seen {
            app.see_notice(n.id.clone());
        }
        if let Some(a) = r.action.and_then(|i| n.actions.get(i))
            && let Ok(command) = egui_pop::model::ids::CommandId::new(&a.id)
        {
            app.run(command, a.args.clone());
        }
        if close {
            app.dismiss_notice(n.id.clone());
        }
        ui.space_role(Space::Group);
    }
    ui.divider();
}

/// The decisions of the open image, their cards and open answer forms.
pub struct Decisions {
    book: Book,
    cards: Vec<Card>,
    /// The answer forms open, by node: the values as edited.
    forms: BTreeMap<String, Params>,
    threshold: f64,
    /// The application's bus, where the answers are asked.
    bus: Option<std::sync::Arc<dyn egui_pop::api::bus::bus_contract::Bus>>,
    /// The library's conflicts and the other nodes' decisions.
    sources: Sources,
}

impl Default for Decisions {
    fn default() -> Self {
        Decisions {
            book: Book::new(),
            cards: Vec::new(),
            forms: BTreeMap::new(),
            threshold: THRESHOLD,
            bus: None,
            sources: Sources::default(),
        }
    }
}

impl std::fmt::Debug for Decisions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decisions")
            .field("cards", &self.cards)
            .field("forms", &self.forms)
            .field("threshold", &self.threshold)
            .field("conflicts", &self.sources.conflicts)
            .field("remote", &self.sources.remote)
            .finish_non_exhaustive()
    }
}

/// The card of a decision waiting, `None` when the graph does not hold
/// it (the book may know nodes of another network).
fn card(book: &Book, graph: &Graph, node: &str, status: Status) -> Option<Card> {
    let id = graph.find(node)?;
    let manifest = graph.manifest(id).ok()??;
    let question = graph.question(id).ok()?;
    let answer = manifest
        .params
        .into_iter()
        .filter(|p| question.get(&p.name).is_none())
        .collect();
    Some(Card {
        node: node.to_string(),
        module: manifest.name,
        description: manifest.description,
        question,
        mode: book.mode(node).ok()?,
        status,
        proposal: book.proposal(node).cloned(),
        answer,
        current: graph.params(id).ok()?.unwrap_or_default(),
    })
}

impl Decisions {
    /// The edit's decisions.
    pub fn book(&self) -> &Book {
        &self.book
    }

    /// The edit's decisions, to answer them (the shell does, on the
    /// viewport's graph).
    pub fn book_mut(&mut self) -> &mut Book {
        &mut self.book
    }

    /// Another edit's decisions: the forms open are closed.
    pub fn set_book(&mut self, book: Book) {
        self.book = book;
        self.forms.clear();
    }

    /// Puts the graph's decision nodes the book does not know in it, in
    /// human mode: with no model configured in the desktop, a person
    /// answers them.
    pub fn adopt(&mut self, graph: &Graph) {
        for id in graph.ids() {
            let decision = graph
                .manifest(id)
                .ok()
                .flatten()
                .is_some_and(|m| m.kind == ModuleKind::Decision);
            let Ok(name) = graph.name(id) else { continue };
            if decision && self.book.mode(name).is_err() {
                self.book.declare(name, Mode::Human);
            }
        }
    }

    /// Makes the cards again from the book and the graph shown (none:
    /// no image open, no card). A question changed on the graph makes
    /// its decision pending again first.
    pub fn refresh(&mut self, graph: Option<&Graph>) {
        let Some(graph) = graph else {
            self.cards.clear();
            self.forms.clear();
            return;
        };
        self.book.follow(graph);
        let book = &self.book;
        self.cards = book
            .waiting()
            .into_iter()
            .filter_map(|(node, status)| card(book, graph, node, status))
            .collect();
        let cards = &self.cards;
        self.forms
            .retain(|node, _| cards.iter().any(|c| c.node == *node));
    }

    /// The decisions waiting, as of the last [`Decisions::refresh`].
    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    /// How many decisions wait: the open image's, the library's
    /// conflicts and the other nodes'.
    pub fn pending(&self) -> usize {
        self.cards.len() + self.sources.conflicts.len() + self.sources.remote.len()
    }

    /// How many of them wait for a person (see [`Card::for_a_person`]; a
    /// conflict and another node's decision always do).
    pub fn for_a_person(&self) -> usize {
        self.cards.iter().filter(|c| c.for_a_person()).count()
            + self.sources.conflicts.len()
            + self.sources.remote.len()
    }

    /// The library's conflicts waiting, as last read.
    pub fn conflicts(&self) -> &[Conflict] {
        &self.sources.conflicts
    }

    /// The decisions waiting on other nodes, as heard.
    pub fn remote(&self) -> &[Remote] {
        &self.sources.remote
    }

    /// Reads the library's conflicts from the desktop's node from now on,
    /// and asks its linked nodes through it.
    pub fn set_node(&mut self, node: std::sync::Arc<dyn NodeRunner>) {
        self.sources.node = Some(node);
        self.sources.stale = true;
    }

    /// Hears the other nodes' decisions: the facts that crossed to the
    /// desktop's node (`listen_local` on `bus`) and those of the nodes it
    /// follows (`events`), answered through `relays`.
    pub fn listen_remote(
        &mut self,
        bus: &dyn egui_pop::api::bus::bus_contract::Bus,
        events: &crate::node_events::NodeEvents,
        relays: crate::jobs::Relays,
    ) {
        let patterns = ["helios.decision.*"];
        let listener = events.listen(REMOTE, &patterns);
        for refused in events.listen_local(
            bus,
            REMOTE,
            BUS_OWNER,
            &patterns,
            [helios_decision::FACTS],
            listener.hand(),
        ) {
            log::warn!(target: "helios", "{REMOTE}: {refused}");
        }
        self.sources.remote_in = Some(listener);
        self.sources.relays = Some(relays);
    }

    /// Takes in what the other sources said since: the conflicts read,
    /// the other nodes' decisions; reads the conflicts again when due.
    /// The wake a read of the conflicts landing calls: a frame of `ctx`.
    pub fn wake_with(&mut self, ctx: &egui::Context) {
        if self.sources.wake.is_none() {
            let ctx = ctx.clone();
            self.sources.wake = Some(std::sync::Arc::new(move || {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }));
        }
    }

    pub fn poll(&mut self) {
        self.sources.poll();
    }

    /// Reads the conflicts again at the next [`Decisions::poll`].
    pub fn read_conflicts_again(&mut self) {
        self.sources.stale = true;
    }

    /// Answers a request about a conflict or another node's decision (not
    /// [`Request::of_the_image`]): through the desktop's node, or the
    /// followed node the decision came through.
    ///
    /// # Errors
    /// The node's refusal (another node's decision keeps it, shown on
    /// its card).
    pub fn answer_source(&mut self, request: Request) -> Result<serde_json::Value, String> {
        self.sources.answer(request)
    }

    /// Keeps a conflict's winner, or its other side.
    pub fn keep(&mut self, id: &str, other: bool) {
        self.ask(Request::Conflict {
            id: id.into(),
            keep_other: other,
        });
    }

    /// Keeps the winner of every conflict of `group`.
    pub fn accept_group(&mut self, group: &str) {
        self.ask(Request::ConflictGroup {
            group: group.into(),
        });
    }

    /// Answers another node's decision with `values` (`{}`: as it stands).
    pub fn answer_remote(&mut self, key: &str, values: serde_json::Value) {
        self.ask(Request::Remote {
            key: key.into(),
            values,
        });
    }

    /// The confidence "Accept all above" takes.
    pub fn threshold(&self) -> f64 {
        self.threshold
    }

    pub fn set_threshold(&mut self, confidence: f64) {
        self.threshold = confidence.clamp(0.0, 1.0);
    }

    /// The decisions whose proposal the model is at least `confidence`
    /// sure of.
    pub fn above(&self, confidence: f64) -> Vec<&str> {
        self.cards
            .iter()
            .filter(|c| c.status == Status::Proposed)
            .filter(|c| c.confidence().is_some_and(|k| k >= confidence))
            .map(|c| c.node.as_str())
            .collect()
    }

    /// Asks on `bus` from now on ([`AnswerDecision`]).
    pub fn set_bus(&mut self, bus: std::sync::Arc<dyn egui_pop::api::bus::bus_contract::Bus>) {
        declare(&*bus);
        self.bus = Some(bus);
    }

    /// Asks `request` on the bus, answered after the drawing; with no
    /// bus (a panel made alone), dropped and logged.
    fn ask(&self, request: Request) {
        match &self.bus {
            Some(bus) => {
                if let Some(defer) = bus.defer() {
                    defer.ask::<AnswerDecision>(request, ());
                } else if let Some(r) = bus.alter::<AnswerDecision>(request, ()).refused {
                    // A bus without `Defer`: heard at once.
                    log::warn!(target: "helios", "{r}");
                }
            }
            None => log::error!(target: "helios", "{ANSWER}: no bus, {request:?} dropped"),
        }
    }

    /// Takes one option of a decision's proposal.
    pub fn accept(&mut self, node: &str, option: usize) {
        self.ask(Request::Accept {
            node: node.into(),
            option,
        });
    }

    /// Takes the best option of every proposal at least `confidence` sure.
    pub fn accept_above(&mut self, confidence: f64) {
        self.ask(Request::AcceptAbove { confidence });
    }

    /// Opens a decision's answer form, filled with the model's best
    /// option, else with the values the graph holds.
    pub fn correct(&mut self, node: &str) -> Result<(), String> {
        let card = self
            .cards
            .iter()
            .find(|c| c.node == node)
            .ok_or_else(|| format!("no decision `{node}` waiting"))?;
        let from = card
            .proposal
            .as_ref()
            .and_then(|p| p.options.first())
            .unwrap_or(&card.current);
        let values = card.answer.iter().fold(Params::new(), |values, spec| {
            let v = from
                .get(&spec.name)
                .or_else(|| card.current.get(&spec.name))
                .cloned()
                .unwrap_or_else(|| spec.kind.default_value());
            values.with(&spec.name, v)
        });
        self.forms.insert(node.to_string(), values);
        Ok(())
    }

    /// A decision's answer form as edited, when open.
    pub fn form(&self, node: &str) -> Option<&Params> {
        self.forms.get(node)
    }

    /// Changes one field of an open answer form.
    pub fn set_field(&mut self, node: &str, name: &str, value: Value) -> Result<(), String> {
        let form = self
            .forms
            .get_mut(node)
            .ok_or_else(|| format!("no answer form open for `{node}`"))?;
        if form.get(name).is_none() {
            return Err(format!("`{node}`'s answer has no `{name}`"));
        }
        form.set(name, value);
        Ok(())
    }

    /// Records an open form's values as the decision's answer.
    pub fn submit(&mut self, node: &str) -> Result<(), String> {
        let values = self
            .forms
            .remove(node)
            .ok_or_else(|| format!("no answer form open for `{node}`"))?;
        self.ask(Request::Decide {
            node: node.into(),
            values,
        });
        Ok(())
    }

    /// Closes an answer form, nothing recorded.
    pub fn close_form(&mut self, node: &str) {
        self.forms.remove(node);
    }

    /// The decisions waiting, as `decision.list` answers: plain values
    /// (numbers, booleans, text, lists).
    pub fn describe(&self) -> serde_json::Value {
        let values = |p: &Params| -> serde_json::Map<String, serde_json::Value> {
            p.iter()
                .map(|(k, v)| (k.to_string(), plain_json(v)))
                .collect()
        };
        let cards: Vec<serde_json::Value> = self
            .cards
            .iter()
            .map(|c| {
                serde_json::json!({
                    "node": c.node,
                    "module": c.module,
                    "description": c.description,
                    "question": values(&c.question),
                    "mode": c.mode,
                    "status": c.status,
                    "for_a_person": c.for_a_person(),
                    "answer": c.answer.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                    "proposal": c.proposal.as_ref().map(|p| serde_json::json!({
                        "model": p.model,
                        "options": p.options.iter().map(&values).collect::<Vec<_>>(),
                        "confidence": p.confidence,
                        "rationale": p.rationale,
                    })),
                })
            })
            .collect();
        serde_json::json!({ "decisions": cards, "threshold": self.threshold })
    }

    /// An answer given as plain JSON (`{"gain": 2}`), each value read as
    /// the answer's parameter of that name expects; a parameter left out
    /// keeps the value the form would start from.
    pub fn values_of(&self, node: &str, json: &serde_json::Value) -> Result<Params, String> {
        let card = self
            .cards
            .iter()
            .find(|c| c.node == node)
            .ok_or_else(|| format!("no decision `{node}` waiting"))?;
        let given = json
            .as_object()
            .ok_or("`values` is an object: parameter names and values")?;
        let mut values = Params::new();
        for (name, v) in given {
            let spec = card
                .answer
                .iter()
                .find(|s| s.name == *name)
                .ok_or_else(|| format!("`{node}`'s answer has no `{name}`"))?;
            values.set(
                name,
                typed(&spec.kind, v)
                    .ok_or_else(|| format!("`{name}`: {v} is not a value of this parameter"))?,
            );
        }
        Ok(values)
    }

    /// The panel: the cards, and "Accept all above" when several
    /// proposals wait.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll();
        let ctx = ui.ctx().clone();
        let text = |m: Message| crate::i18n::text(&ctx, m);
        if self.pending() == 0 {
            ui.muted(text(Message::new(
                "gui-decisions-none",
                "No decision waiting for an answer",
            )));
            return;
        }
        ui.section_title(text(
            Message::new("gui-decisions-count", "{ $count } decisions waiting")
                .with("count", self.pending()),
        ));
        let proposed = self
            .cards
            .iter()
            .filter(|c| c.status == Status::Proposed)
            .count();
        if proposed >= 2 {
            ui.horizontal(|ui| {
                let above = self.above(self.threshold).len();
                let label = text(
                    Message::new(
                        "gui-decisions-accept-above",
                        "Accept the { $count } above { $percent } %",
                    )
                    .with("count", above)
                    .with("percent", percent(self.threshold)),
                );
                let r = ui
                    .add_enabled_ui(above > 0, |ui| {
                        helios_ui::action(ui, Action::Secondary, &label)
                    })
                    .inner;
                crate::name_rect(&ctx, "helios.decisions.accept_above", r.rect);
                if r.clicked() {
                    self.accept_above(self.threshold);
                }
                let hint = text(Message::new(
                    "gui-decisions-threshold-hint",
                    "How sure the model must be for its proposal to be taken",
                ));
                let mut t = self.threshold;
                // Named by its hint: egui-pop 0.13's sliders name
                // themselves by their label, and a blank one stops a
                // debug build.
                let r = Slider::new(&mut t, &hint, 0.0..=1.0)
                    .step(0.05)
                    .display_scale(100.0)
                    .precision(0)
                    .unit("%")
                    .show(ui)
                    .response;
                let _ = r.tip(&hint);
                if t != self.threshold {
                    self.set_threshold(t);
                }
            });
        }
        let cards = self.cards.clone();
        let conflicts = self.sources.conflicts.clone();
        let remote = self.sources.remote.clone();
        helios_ui::scroll(ui, "helios.decisions.scroll", Scroll::Region, |ui| {
            for card in &cards {
                ui.space_role(Space::Group);
                ui.card(Tone::Neutral, |ui| self.card_ui(ui, card));
            }
            for r in &remote {
                ui.space_role(Space::Group);
                ui.card(Tone::Neutral, |ui| self.remote_ui(ui, r));
            }
            for (i, c) in conflicts.iter().enumerate() {
                ui.space_role(Space::Group);
                // The group's action once, on its first card.
                let first = !conflicts[..i].iter().any(|o| o.group == c.group);
                let group = if first {
                    conflicts.iter().filter(|o| o.group == c.group).count()
                } else {
                    0
                };
                ui.card(Tone::Neutral, |ui| self.conflict_ui(ui, c, group));
            }
        });
    }

    /// One card: what the decision asks, the proposal, Accept and
    /// Correct, the answer form when open. Drawn by the panel; the graph
    /// view draws it next to its node.
    pub fn card_ui(&mut self, ui: &mut Ui, card: &Card) {
        let ctx = ui.ctx().clone();
        let text = |m: Message| crate::i18n::text(&ctx, m);
        let node = card.node.as_str();
        let r = ui.text_role(
            TextRole::Section,
            if card.description.is_empty() {
                card.module.clone()
            } else {
                card.description.clone()
            },
        );
        crate::name_rect(&ctx, &format!("helios.decisions.{node}"), r.rect);
        let mode = match card.mode {
            Mode::Human => Message::new("gui-decisions-mode-human", "{ $node }: answered by you")
                .with("node", node),
            Mode::AiAssisted => Message::new(
                "gui-decisions-mode-assisted",
                "{ $node }: a model proposes, you settle",
            )
            .with("node", node),
            Mode::FullAi => Message::new(
                "gui-decisions-mode-full-ai",
                "{ $node }: decided by a model, you may answer instead",
            )
            .with("node", node),
        };
        ui.muted(text(mode));
        for (name, value) in card.question.iter() {
            ui.text_role(TextRole::Body, format!("{name}: {}", plain(value)));
        }
        if let Some(p) = &card.proposal {
            ui.text_role(
                TextRole::Body,
                text(
                    Message::new("gui-decisions-proposal", "{ $model } proposes:")
                        .with("model", p.model.name.as_str()),
                ),
            );
            if let Some(best) = p.options.first() {
                for spec in &card.answer {
                    if let Some(v) = best.get(&spec.name) {
                        let (label, shown) = field_text(&ctx, card, spec, v);
                        ui.text_role(TextRole::Body, format!("  {label}: {shown}"));
                    }
                }
            }
            if p.options.len() > 1 {
                ui.muted(text(
                    Message::new("gui-decisions-other-options", "{ $count } other options")
                        .with("count", p.options.len() - 1),
                ));
            }
            if let Some(c) = p.confidence {
                let sure = text(
                    Message::new("gui-decisions-confidence", "Confidence: { $percent } %")
                        .with("percent", percent(c)),
                );
                ui.text_role(TextRole::Body, &sure);
                helios_ui::progress(ui, Progress::Row, &sure, Some(c as f32));
            }
            if !p.rationale.is_empty() {
                ui.text_role(
                    TextRole::Body,
                    text(
                        Message::new("gui-decisions-why", "Why: { $why }")
                            .with("why", p.rationale.as_str()),
                    ),
                );
            }
        } else if card.mode != Mode::Human {
            ui.muted(text(Message::new(
                "gui-decisions-waiting-model",
                "Waiting for the model",
            )));
        }
        if self.forms.contains_key(node) {
            self.form_ui(ui, card);
            return;
        }
        ui.horizontal(|ui| {
            if card.proposal.is_some() {
                let r = helios_ui::action(
                    ui,
                    Action::Primary,
                    &text(Message::new("gui-decisions-accept", "Accept")),
                );
                crate::name_rect(&ctx, &format!("helios.decisions.{node}.accept"), r.rect);
                if r.clicked() {
                    self.accept(node, 0);
                }
                let r = helios_ui::action(
                    ui,
                    Action::Secondary,
                    &text(Message::new("gui-decisions-correct", "Correct…")),
                )
                .tip(text(Message::new(
                    "gui-decisions-correct-hint",
                    "Change the proposal before it is recorded",
                )));
                crate::name_rect(&ctx, &format!("helios.decisions.{node}.correct"), r.rect);
                if r.clicked() {
                    let _ = self.correct(node);
                }
            } else {
                let r = helios_ui::action(
                    ui,
                    Action::Secondary,
                    &text(Message::new("gui-decisions-answer", "Answer…")),
                );
                crate::name_rect(&ctx, &format!("helios.decisions.{node}.correct"), r.rect);
                if r.clicked() {
                    let _ = self.correct(node);
                }
            }
        });
    }

    /// A library conflict's card: "Rating: 5 on PC, 2 on NAS", keep the
    /// winner (the default), keep the other, and, with others like it,
    /// keep the latest for the whole group (`group`: how many its first
    /// card's group holds, 0 on the others).
    fn conflict_ui(&mut self, ui: &mut Ui, c: &Conflict, group: usize) {
        let ctx = ui.ctx().clone();
        let text = |m: Message| crate::i18n::text(&ctx, m);
        let what = subject(&ctx, c);
        let (winner, other) = (
            shown_value(&ctx, &c.winner.value),
            shown_value(&ctx, &c.other.value),
        );
        let title = text(
            Message::new(
                "gui-decisions-conflict",
                "{ $what }: { $winner } on { $winner_node }, { $other } on { $other_node }",
            )
            .with("what", what.as_str())
            .with("winner", winner.as_str())
            .with("winner_node", c.winner.node.as_str())
            .with("other", other.as_str())
            .with("other_node", c.other.node.as_str()),
        );
        let r = ui.text_role(TextRole::Section, &title);
        let id = c.id.as_str();
        crate::name_rect(&ctx, &format!("helios.decisions.conflict.{id}"), r.rect);
        ui.horizontal_wrapped(|ui| {
            let keep = |value: &str, node: &str| {
                text(
                    Message::new("gui-decisions-conflict-keep", "Keep { $value } ({ $node })")
                        .with("value", value)
                        .with("node", node),
                )
            };
            let r = helios_ui::action(ui, Action::Primary, &keep(&winner, &c.winner.node)).tip(
                text(Message::new(
                    "gui-decisions-conflict-keep-winner-hint",
                    "The latest change, kept unless you choose otherwise",
                )),
            );
            crate::name_rect(
                &ctx,
                &format!("helios.decisions.conflict.{id}.winner"),
                r.rect,
            );
            if r.clicked() {
                self.keep(id, false);
            }
            let r = helios_ui::action(ui, Action::Secondary, &keep(&other, &c.other.node)).tip(
                text(Message::new(
                    "gui-decisions-conflict-keep-other-hint",
                    "Written again as a new change, which every node then takes",
                )),
            );
            crate::name_rect(
                &ctx,
                &format!("helios.decisions.conflict.{id}.other"),
                r.rect,
            );
            if r.clicked() {
                self.keep(id, true);
            }
            if group > 1 {
                let r = helios_ui::action(
                    ui,
                    Action::Secondary,
                    &text(
                        Message::new(
                            "gui-decisions-conflict-group",
                            "Keep the latest for all { $count } { $what } conflicts",
                        )
                        .with("count", group)
                        .with("what", what.as_str()),
                    ),
                );
                crate::name_rect(
                    &ctx,
                    &format!("helios.decisions.conflict.{id}.group"),
                    r.rect,
                );
                if r.clicked() {
                    self.accept_group(&c.group);
                }
            }
        });
    }

    /// Another node's decision: its node's badge (the jobs centre's, the
    /// node named by its tip), what waits, Accept as it stands; a refusal
    /// said by a warning symbol whose tip gives the reason.
    fn remote_ui(&mut self, ui: &mut Ui, r: &Remote) {
        use egui_pop::core::indicator::{Indicator, Tone as Mark};
        let ctx = ui.ctx().clone();
        let text = |m: Message| crate::i18n::text(&ctx, m);
        let key = r.key();
        let on = text(
            Message::new("gui-job-on-node", "On { $node }")
                .with("node", crate::host::node_name(&r.vault_id)),
        );
        ui.horizontal(|ui| {
            ui.add(
                Indicator::icon(crate::host::NODE_JOB_ICON)
                    .tone(Mark::Muted)
                    .name(on.clone())
                    .tooltip(on.clone()),
            );
            let t = ui.text_role(
                TextRole::Section,
                text(
                    Message::new("gui-decisions-remote", "{ $node } waits for an answer")
                        .with("node", r.node.as_str()),
                ),
            );
            crate::name_rect(&ctx, &format!("helios.decisions.remote.{key}"), t.rect);
            if let Some(why) = &r.refused {
                let refused = text(
                    Message::new("gui-decisions-remote-refused", "Refused: { $why }")
                        .with("why", why.as_str()),
                );
                ui.add(
                    Indicator::icon("phosphor:warning")
                        .tone(Mark::Warning)
                        .name(refused.clone())
                        .tooltip(refused),
                );
            }
        });
        let r = helios_ui::action(
            ui,
            Action::Primary,
            &text(Message::new("gui-decisions-accept", "Accept")),
        )
        .tip(text(Message::new(
            "gui-decisions-remote-accept-hint",
            "Answered on that node, if it allows this one to",
        )));
        crate::name_rect(
            &ctx,
            &format!("helios.decisions.remote.{key}.accept"),
            r.rect,
        );
        if r.clicked() {
            self.answer_remote(&key, serde_json::json!({}));
        }
    }

    /// The answer form: a field per parameter of the answer, by its kind.
    fn form_ui(&mut self, ui: &mut Ui, card: &Card) {
        let ctx = ui.ctx().clone();
        let text = |m: Message| crate::i18n::text(&ctx, m);
        let node = card.node.as_str();
        let Some(mut values) = self.forms.get(node).cloned() else {
            return;
        };
        for spec in &card.answer {
            let Some(value) = values.get(&spec.name).cloned() else {
                continue;
            };
            let (label, shown) = field_text(&ctx, card, spec, &value);
            let edited = ui
                .push_id(&spec.name, |ui| {
                    field(ui, card, spec, value, &label, &shown)
                })
                .inner;
            if let Some(v) = edited {
                values.set(&spec.name, v);
            }
        }
        self.forms.insert(node.to_string(), values);
        ui.horizontal(|ui| {
            let r = helios_ui::action(
                ui,
                Action::Primary,
                &text(Message::new("gui-decisions-record", "Record")),
            );
            crate::name_rect(&ctx, &format!("helios.decisions.{node}.record"), r.rect);
            if r.clicked() {
                let _ = self.submit(node);
            }
            if helios_ui::action(
                ui,
                Action::Secondary,
                &text(Message::new("gui-decisions-cancel", "Cancel")),
            )
            .clicked()
            {
                self.close_form(node);
            }
        });
    }
}

/// A confidence as a whole percentage.
fn percent(confidence: f64) -> i64 {
    (confidence * 100.0).round() as i64
}

/// A value as plain JSON.
fn plain_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Float(x) => serde_json::json!(x),
        Value::Int(x) => serde_json::json!(x),
        Value::Bool(x) => serde_json::json!(x),
        Value::Choice(t) | Value::Text(t) => serde_json::json!(t),
        Value::List(l) => serde_json::json!(l),
        Value::Ints(l) => serde_json::json!(l),
    }
}

/// A plain JSON value as a parameter of this kind expects it.
fn typed(kind: &ParamKind, v: &serde_json::Value) -> Option<Value> {
    Some(match kind {
        ParamKind::Float { .. } => Value::Float(v.as_f64()?),
        ParamKind::Int { .. } => Value::Int(v.as_i64()?),
        ParamKind::Bool { .. } => Value::Bool(v.as_bool()?),
        ParamKind::Choice { .. } => Value::Choice(v.as_str()?.to_string()),
        ParamKind::Text { .. } => Value::Text(v.as_str()?.to_string()),
        ParamKind::Floats { .. } => Value::List(
            v.as_array()?
                .iter()
                .map(serde_json::Value::as_f64)
                .collect::<Option<_>>()?,
        ),
        ParamKind::Ints { .. } => Value::Ints(
            v.as_array()?
                .iter()
                .map(serde_json::Value::as_i64)
                .collect::<Option<_>>()?,
        ),
    })
}

/// A value as plain text.
fn plain(v: &Value) -> String {
    match v {
        Value::Float(x) => format!("{x}"),
        Value::Int(x) => x.to_string(),
        Value::Bool(x) => x.to_string(),
        Value::Choice(t) | Value::Text(t) => t.clone(),
        Value::List(l) => format!("{l:?}"),
        Value::Ints(l) => format!("{l:?}"),
    }
}

/// A field's label and value in the language of `ctx`, through the
/// parameter's descriptor (its module's translations, unit, precision).
fn field_text(ctx: &egui::Context, card: &Card, spec: &ParamSpec, v: &Value) -> (String, String) {
    let mut d = Descriptor::from_spec(spec, None);
    d.module = Some(card.module.clone());
    let path = helios_values::node_path(&card.node, &spec.name);
    let label = crate::params::label(ctx, &path, &d);
    let shown = match (&spec.kind, v) {
        (ParamKind::Choice { .. }, Value::Choice(c)) => crate::params::choice(ctx, &path, &d, c),
        // A mask, or any long text: not spelled out.
        (ParamKind::Text { .. }, Value::Text(t)) if t.len() > 64 => "…".into(),
        _ => crate::params::shown_in(&crate::i18n::locale(ctx), &d, v),
    };
    (label, shown)
}

/// One field of the answer form, labelled `label`; the value when it was
/// changed. A number is egui-pop's slider (its label inside the bar); a
/// list or a long text (a mask) is shown, not edited here.
fn field(
    ui: &mut Ui,
    card: &Card,
    spec: &ParamSpec,
    value: Value,
    label: &str,
    shown: &str,
) -> Option<Value> {
    let id = format!("helios.decisions.{}.{}", card.node, spec.name);
    let (r, changed) = match (&spec.kind, value) {
        (ParamKind::Float { min, max, .. }, Value::Float(mut x)) => {
            let out = Slider::new(&mut x, label, *min..=*max).show(ui);
            let changed = out.response.changed().then_some(Value::Float(x));
            (out.response, changed)
        }
        (ParamKind::Int { min, max, .. }, Value::Int(n)) => {
            let mut x = n as f64;
            let out = Slider::new(&mut x, label, *min as f64..=*max as f64)
                .integer()
                .show(ui);
            let changed = out
                .response
                .changed()
                .then_some(Value::Int(x.round() as i64));
            (out.response, changed)
        }
        (ParamKind::Bool { .. }, Value::Bool(mut x)) => {
            let r = widgets::checkbox(ui, &mut x, label);
            let changed = r.changed().then_some(Value::Bool(x));
            (r, changed)
        }
        (ParamKind::Choice { options, .. }, Value::Choice(c)) => {
            let ctx = ui.ctx().clone();
            let mut d = Descriptor::from_spec(spec, None);
            d.module = Some(card.module.clone());
            let path = helios_values::node_path(&card.node, &spec.name);
            let mut picked = None;
            let r = ui
                .horizontal(|ui| {
                    ui.text_role(TextRole::Body, label);
                    ui.combo_box(widgets::combo_box(&id).selected_text(shown), |ui| {
                        for o in options {
                            let word = crate::params::choice(&ctx, &path, &d, o);
                            if widgets::selectable_label(ui, *o == c, word).clicked() && *o != c {
                                picked = Some(Value::Choice(o.clone()));
                            }
                        }
                    })
                    .response
                })
                .inner;
            egui_pop::core::a11y::name(&r, egui::Role::ComboBox, label);
            (r, picked)
        }
        (ParamKind::Text { .. }, Value::Text(mut t)) if t.len() <= 64 => {
            let out = ui
                .horizontal(|ui| {
                    ui.text_role(TextRole::Body, label);
                    Input::text(&mut t, label).id_salt(&id).show(ui)
                })
                .inner;
            let changed = out.changed.then_some(Value::Text(t));
            (out.response, changed)
        }
        _ => (
            ui.horizontal(|ui| {
                ui.text_role(TextRole::Body, label);
                ui.muted(shown)
            })
            .inner,
            None,
        ),
    };
    crate::name_rect(ui.ctx(), &id, r.rect);
    changed
}

// ---------------------------------------------------------------------------
// The panel's other sources: the library's conflicts and the decisions
// waiting on linked nodes.

/// The listener of the decisions facts of other nodes
/// ([`Decisions::listen_remote`]).
pub const REMOTE: &str = "helios.decisions.remote";

/// How often the library's conflicts are read again while nothing said
/// they changed.
pub const CONFLICTS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// Runs a command on the desktop's own node: `nodes.conflicts`, its
/// answers, and `nodes.request` for a linked node's decision.
pub trait NodeRunner: Send + Sync {
    /// Runs `command` with `params` and answers what it answered.
    ///
    /// # Errors
    /// The node's refusal.
    fn run(&self, command: &str, params: serde_json::Value) -> Result<serde_json::Value, String>;
}

impl NodeRunner for helios_inspect::client::Client {
    fn run(&self, command: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
        self.call_with(
            command,
            params,
            helios_inspect::client::CallMeta::origin("user"),
        )
        .wait()
        .map_err(|e| e.message)
    }
}

/// A side of a library conflict: its value, the node that wrote it, when.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub value: serde_json::Value,
    /// The node's name (its vault id when unknown).
    pub node: String,
    /// When it was written, in seconds, when said.
    pub at: Option<u64>,
}

impl Side {
    fn of(v: &serde_json::Value) -> Side {
        Side {
            value: v["value"].clone(),
            node: v["name"]
                .as_str()
                .or_else(|| v["node"].as_str())
                .unwrap_or_default()
                .to_string(),
            at: v["at"].as_u64(),
        }
    }
}

/// A library conflict waiting, as `nodes.conflicts` lists it: two nodes
/// wrote one thing apart, the rule kept the later write (the default).
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    /// Its decision id.
    pub id: String,
    /// Its kind (`field`, `album`, `stack`…) and, for a photo's field,
    /// which field.
    pub kind: String,
    pub field: Option<String>,
    /// The group of similar decisions (`field:rating`, `album`).
    pub group: String,
    pub winner: Side,
    pub other: Side,
}

impl Conflict {
    /// One decision of `nodes.conflicts`'s answer.
    pub fn of(d: &serde_json::Value) -> Option<Conflict> {
        Some(Conflict {
            id: d["id"].as_str()?.to_string(),
            kind: d["kind"].as_str().unwrap_or_default().to_string(),
            field: d["field"].as_str().map(str::to_string),
            group: d["group"].as_str().unwrap_or_default().to_string(),
            winner: Side::of(&d["winner"]),
            other: Side::of(&d["other"]),
        })
    }
}

/// A decision waiting on another node, heard as its facts crossed to the
/// desktop's node (`helios.decision.pending`, origin `node:<vault id>`).
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    /// The node the desktop heard it through: its own
    /// ([`crate::node_events::LOCAL`]) or a followed node's link name.
    pub via: String,
    /// The vault id of the node it waits on.
    pub vault_id: String,
    /// The decision node's name there.
    pub node: String,
    pub mode: Mode,
    /// Why the last answer was refused (not granted, answered already…).
    pub refused: Option<String>,
}

impl Remote {
    /// Its id in the panel: `<via>/<vault id>/<node>`.
    pub fn key(&self) -> String {
        format!("{}/{}/{}", self.via, self.vault_id, self.node)
    }
}

/// What the panel asks of the library's conflicts and other nodes'
/// decisions ([`Request::Conflict`], [`Request::ConflictGroup`],
/// [`Request::Remote`]): answered here, not on the viewport's graph.
pub(crate) struct Sources {
    /// Wakes the interface when a read of the conflicts lands.
    pub(crate) wake: Option<helios_shell::handback::Wake>,
    node: Option<std::sync::Arc<dyn NodeRunner>>,
    relays: Option<crate::jobs::Relays>,
    remote_in: Option<crate::node_events::Listener>,
    conflicts: Vec<Conflict>,
    remote: Vec<Remote>,
    /// The read of the conflicts on its way.
    reading: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
    read_at: Option<std::time::Instant>,
    /// Read again at the next poll.
    stale: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Sources {
            node: None,
            relays: None,
            remote_in: None,
            conflicts: Vec::new(),
            remote: Vec::new(),
            wake: None,
            reading: None,
            read_at: None,
            stale: true,
        }
    }
}

impl Sources {
    /// Takes what came: the conflicts read, the other nodes' decision
    /// facts; starts a read of the conflicts when due.
    fn poll(&mut self) {
        if let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok(Ok(answer)) => {
                    self.conflicts = answer["decisions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Conflict::of)
                        .collect();
                    self.reading = None;
                }
                Ok(Err(e)) => {
                    log::debug!(target: "helios", "nodes.conflicts: {e}");
                    self.reading = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.reading = None,
            }
        }
        if let Some(node) = &self.node
            && self.reading.is_none()
            && (self.stale || self.read_at.is_none_or(|t| t.elapsed() >= CONFLICTS_EVERY))
        {
            self.stale = false;
            self.read_at = Some(std::time::Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            let (node, wake) = (node.clone(), self.wake.clone());
            let spawned = std::thread::Builder::new()
                .name("helios-conflicts".into())
                .spawn(move || {
                    let _ =
                        tx.send(node.run(helios_node_core::conflicts::LIST, serde_json::json!({})));
                    if let Some(wake) = wake {
                        wake();
                    }
                });
            match spawned {
                Ok(_) => self.reading = Some(rx),
                Err(e) => log::warn!(target: "helios", "nodes.conflicts: {e}"),
            }
        }
        let heard: Vec<crate::node_events::NodeEvent> = self
            .remote_in
            .as_ref()
            .map(|l| l.try_iter().collect())
            .unwrap_or_default();
        for e in heard {
            self.heard(&e);
        }
    }

    /// A decision fact of another node: a decision waiting shows, one
    /// answered goes.
    fn heard(&mut self, e: &crate::node_events::NodeEvent) {
        let Some(vault_id) = e.event.source.strip_prefix(crate::relay::PREFIX) else {
            return;
        };
        let Some(node) = e.event.payload["node"].as_str() else {
            return;
        };
        let same = |r: &Remote| r.via == e.node && r.vault_id == vault_id && r.node == node;
        match e.event.kind {
            "helios.decision.pending" | "helios.decision.proposed" => {
                let mode = serde_json::from_value(e.event.payload["mode"].clone())
                    .unwrap_or(Mode::AiAssisted);
                if let Some(r) = self.remote.iter_mut().find(|r| same(r)) {
                    if e.event.kind == "helios.decision.pending" {
                        r.mode = mode;
                    }
                } else {
                    self.remote.push(Remote {
                        via: e.node.clone(),
                        vault_id: vault_id.to_string(),
                        node: node.to_string(),
                        mode,
                        refused: None,
                    });
                }
            }
            "helios.decision.answered" => self.remote.retain(|r| !same(r)),
            _ => {}
        }
    }

    /// Answers a request about a conflict or another node's decision.
    fn answer(&mut self, request: Request) -> Result<serde_json::Value, String> {
        use helios_node_core::conflicts::{ACCEPT_GROUP, RESOLVE};
        let node = || {
            self.node
                .clone()
                .ok_or_else(|| "no library open: no conflict to answer".to_string())
        };
        match request {
            Request::Conflict { id, keep_other } => {
                let keep = if keep_other { "other" } else { "winner" };
                let answer = node()?.run(RESOLVE, serde_json::json!({ "id": id, "keep": keep }))?;
                self.conflicts.retain(|c| c.id != id);
                self.stale = true;
                Ok(answer)
            }
            Request::ConflictGroup { group } => {
                let answer = node()?.run(ACCEPT_GROUP, serde_json::json!({ "group": group }))?;
                self.conflicts.retain(|c| c.group != group);
                self.stale = true;
                Ok(answer)
            }
            Request::Remote { key, values } => {
                let r = self
                    .remote
                    .iter()
                    .find(|r| r.key() == key)
                    .cloned()
                    .ok_or_else(|| format!("no decision `{key}` waiting"))?;
                let input = serde_json::json!({ "node": r.node, "values": values });
                let asked = self.ask_remote(&r, input);
                match &asked {
                    Ok(_) => self.remote.retain(|x| x.key() != key),
                    Err(e) => {
                        if let Some(x) = self.remote.iter_mut().find(|x| x.key() == key) {
                            x.refused = Some(e.clone());
                        }
                    }
                }
                asked
            }
            other => Err(format!("{other:?} is the open image's")),
        }
    }

    /// `helios.decision.answer` to the node `r` waits on, through the
    /// node the desktop heard it from: its own (`nodes.request`), or a
    /// followed node (the same, on its control endpoint). The target
    /// checks its grant.
    fn ask_remote(
        &self,
        r: &Remote,
        input: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        use helios_node_core::cross_requests::DECISION_ANSWER;
        if r.via == crate::node_events::LOCAL {
            let node = self
                .node
                .clone()
                .ok_or_else(|| "no node to ask through".to_string())?;
            return node.run(
                helios_node_core::nodes::REQUEST,
                serde_json::json!({ "id": r.vault_id, "request": DECISION_ANSWER, "input": input }),
            );
        }
        let relays = self
            .relays
            .as_ref()
            .ok_or_else(|| format!("node {} is not followed", r.via))?;
        let relays = relays.borrow();
        let relay = relays
            .get(&r.via)
            .ok_or_else(|| format!("node {} is not followed", r.via))?;
        crate::relay::ask_linked(relay.link(), &r.vault_id, DECISION_ANSWER, input)
    }
}

/// A conflict's subject, as its card names it: the photo's field, or
/// what kind of thing it is.
fn subject(ctx: &egui::Context, c: &Conflict) -> String {
    let m = match (c.kind.as_str(), c.field.as_deref()) {
        (_, Some("rating")) => Message::new("gui-decisions-conflict-rating", "Rating"),
        (_, Some("rejected")) => Message::new("gui-decisions-conflict-rejected", "Rejected"),
        (_, Some("picked")) => Message::new("gui-decisions-conflict-picked", "Picked"),
        (_, Some("labels")) => Message::new("gui-decisions-conflict-labels", "Labels"),
        (_, Some("tags")) => Message::new("gui-decisions-conflict-tags", "Tags"),
        (_, Some("title")) => Message::new("gui-decisions-conflict-title", "Title"),
        (_, Some("description")) => {
            Message::new("gui-decisions-conflict-description", "Description")
        }
        (_, Some("creator")) => Message::new("gui-decisions-conflict-creator", "Creator"),
        (_, Some("copyright")) => Message::new("gui-decisions-conflict-copyright", "Copyright"),
        (_, Some("rotation")) => Message::new("gui-decisions-conflict-rotation", "Rotation"),
        ("album", None) => Message::new("gui-decisions-conflict-album", "Album"),
        ("stack", None) => Message::new("gui-decisions-conflict-stack", "Stack"),
        ("support", None) => Message::new("gui-decisions-conflict-support", "Storage"),
        ("rule", None) => Message::new("gui-decisions-conflict-rule", "Backup rule"),
        ("node", None) => Message::new("gui-decisions-conflict-node", "Node placement"),
        // Another field, or another kind: its own word.
        (other, None) | (_, Some(other)) => return other.to_string(),
    };
    crate::i18n::text(ctx, m)
}

/// A conflict's value as plain text: a number, a word, a list joined.
fn shown_value(ctx: &egui::Context, v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => {
            crate::i18n::text(ctx, Message::new("gui-decisions-conflict-none", "none"))
        }
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_string))
            .collect::<Vec<_>>()
            .join(", "),
        serde_json::Value::Object(_) => "…".into(),
        other => other.to_string(),
    }
}
