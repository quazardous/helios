//! Decision prompts on the desktop: a decision waiting for an answer
//! shows as a card in the Decisions panel and stops the render; Accept,
//! Correct and "accept all above" answer it through the edit's book, and
//! the render goes on; the status bar's badge counts what waits; an
//! agent's answer removes the card.

use std::time::Duration;

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::core::indicator::{self, Tone};
use helios_core::*;
use helios_decision::{Book, Decider, Mode, Model};
use helios_gui::decisions::{MARK, PANEL};
use helios_gui::engine_source::Stats;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::json;

/// A judgment: how much to brighten. The answer is its `gain`.
struct HowBright;

impl Module for HowBright {
    type Plan = f32;

    fn manifest(&self) -> Manifest {
        Manifest {
            name: "how_bright".into(),
            version: 1,
            description: "how much to brighten".into(),
            params: vec![ParamSpec::float("gain", "decided factor", 0.0, 4.0, 1.0)],
            inputs: vec![PortSpec::image("input", 4)],
            outputs: vec![PortSpec::image("output", 4)],
            context: vec![],
            needs: Needs::default(),
            kind: ModuleKind::Decision,
            family: Family::Ai,
            role: Role::General,
        }
    }

    fn prepare(&self, params: &Params, _: &Context) -> Result<f32, String> {
        Ok(params.float("gain") as f32)
    }

    fn process(&self, gain: &f32, inputs: &[&Image], output: Region) -> Result<Vec<Image>, String> {
        let input = inputs[0].sample(output);
        Ok(vec![Image::new(
            output,
            4,
            input.data().iter().map(|v| v * gain).collect(),
        )])
    }
}

/// A judgment asked a question: how much to brighten, for a `target`
/// (its question, set like any parameter).
struct HowBrightFor;

impl Module for HowBrightFor {
    type Plan = f32;

    fn manifest(&self) -> Manifest {
        Manifest {
            name: "how_bright_for".into(),
            params: vec![
                ParamSpec::float("gain", "decided factor", 0.0, 4.0, 1.0),
                ParamSpec::float("target", "the brightness aimed at", 0.0, 1.0, 0.5),
            ],
            ..HowBright.manifest()
        }
    }

    fn question(&self) -> Vec<String> {
        vec!["target".into()]
    }

    fn prepare(&self, params: &Params, c: &Context) -> Result<f32, String> {
        HowBright.prepare(params, c)
    }

    fn process(&self, gain: &f32, inputs: &[&Image], output: Region) -> Result<Vec<Image>, String> {
        HowBright.process(gain, inputs, output)
    }
}

fn gain(g: f64) -> Params {
    Params::new().with("gain", Value::Float(g))
}

fn model() -> Model {
    Model {
        name: "judge".into(),
        version: "1".into(),
    }
}

/// A source through decisions named `names`, one after the other; the
/// last one is shown.
fn network(names: &[&str]) -> (Graph, NodeId) {
    let mut g = Graph::new();
    let mut at = g.add_source(
        "source",
        Image::from_fn(Region::sized(64, 48), 4, |x, _, c| match c {
            3 => 1.0,
            _ => 0.1 + x as f32 / 200.0,
        }),
    );
    let mut port = graph::SOURCE_PORT.to_string();
    for name in names {
        let d = g
            .add_module(name, ModuleRef::new(HowBright), &Params::new())
            .unwrap();
        g.connect(at, &port, d, "input").unwrap();
        at = d;
        port = "output".into();
    }
    (g, at)
}

/// A shell showing `names` behind one another, each AI-assisted with a
/// proposal the model is `confidence` sure of, or in human mode for none.
fn shell(decisions: &[(&str, Option<f64>)]) -> Shell {
    let names: Vec<&str> = decisions.iter().map(|(n, _)| *n).collect();
    let (g, shown) = network(&names);
    let mut book = Book::new();
    for (name, confidence) in decisions {
        match confidence {
            Some(c) => {
                book.declare(name, Mode::AiAssisted);
                book.propose(&g, name, vec![gain(2.0), gain(1.5)], model(), vec![], 1)
                    .unwrap();
                book.explain(name, *c, "an overcast sky").unwrap();
            }
            None => book.declare(name, Mode::Human),
        }
    }
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_view_source(g, shown, "output").unwrap();
    shell.set_decisions(book).unwrap();
    shell
}

/// Steps a few frames: the viewport keeps asking for frames while it
/// renders, so `run` (until nothing more is asked) never ends here; a
/// command queued is applied at the next frame, its answer drawn after.
fn frames(h: &mut Harness<'_, Shell>) {
    for _ in 0..3 {
        h.step();
    }
}

fn harness<'a>(shell: Shell) -> Harness<'a, Shell> {
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.step();
    h.state_mut()
        .run(&format!("{PANEL}.focus"), json!(null), Origin::User)
        .unwrap();
    frames(&mut h);
    h
}

/// Steps frames, waiting after each for the render threads, until `done`
/// holds.
fn until(h: &mut Harness<'_, Shell>, done: impl Fn(&Shell) -> bool) {
    for _ in 0..40 {
        h.step();
        let stats = h.state().viewport_stats();
        assert!(
            stats.wait_idle(Duration::from_mins(1)),
            "the render thread never answered: {stats:?}"
        );
        h.step();
        if done(h.state()) {
            return;
        }
    }
    panic!("never got there: {:?}", h.state().viewport_stats());
}

fn tiles(s: &Shell) -> u64 {
    Stats::get(&s.viewport_stats().tiles)
}

fn failed(s: &Shell) -> u64 {
    Stats::get(&s.viewport_stats().failed)
}

fn badge(h: &Harness<'_, Shell>) -> Option<indicator::Record> {
    indicator::find(&h.ctx, MARK).filter(|r| r.shown)
}

fn decider(s: &Shell, node: &str) -> Decider {
    s.decisions().book().answer(node).unwrap().decider.clone()
}

#[test]
fn a_pending_decision_shows_a_card_and_accept_lets_the_render_through() {
    let mut h = harness(shell(&[("sky", Some(0.9))]));
    // Nothing renders while the decision waits.
    until(&mut h, |s| failed(s) > 0);
    assert_eq!(tiles(h.state()), 0);

    // Its card: the question, the proposal, how sure and why.
    {
        let s = h.state();
        let cards = s.decisions().cards().to_vec();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].node, "sky");
        assert_eq!(cards[0].description, "how much to brighten");
        let proposal = cards[0].proposal.as_ref().unwrap();
        assert_eq!(proposal.confidence, Some(0.9));
        assert_eq!(proposal.rationale, "an overcast sky");
        assert!(s.target_rect("helios.decisions.sky").is_ok());
        assert!(s.target_rect("helios.decisions.sky.accept").is_ok());
    }
    assert!(h.query_by_label_contains("Why: an overcast sky").is_some());

    // Accepted: recorded as the user's, the card goes, the render goes on.
    h.state_mut().decisions_mut().accept("sky", 0);
    frames(&mut h);
    assert_eq!(
        decider(h.state(), "sky"),
        Decider::Accepted {
            who: "user".into(),
            model: model()
        }
    );
    assert_eq!(
        h.state().decisions().book().answer("sky").unwrap().values,
        gain(2.0)
    );
    assert!(h.state().decisions().cards().is_empty());
    until(&mut h, |s| tiles(s) > 0);
    assert!(h.query_by_label_contains("No decision waiting").is_some());
}

/// A card's Accept clicked while the panel is drawn is answered in the
/// same frame, once the panels are drawn: never left for the next one.
#[test]
fn a_click_on_accept_is_answered_in_the_frame_it_is_made() {
    let mut h = harness(shell(&[("sky", Some(0.9))]));
    until(&mut h, |s| failed(s) > 0);
    h.get_by_label("Accept").click();
    // One frame: the click is seen while the panel draws, answered after.
    h.step();
    assert_eq!(
        decider(h.state(), "sky"),
        Decider::Accepted {
            who: "user".into(),
            model: model()
        }
    );
}

#[test]
fn correct_records_the_corrected_answer() {
    let mut h = harness(shell(&[("sky", Some(0.6))]));
    // The form opens on the model's best option.
    h.state_mut().decisions_mut().correct("sky").unwrap();
    frames(&mut h);
    assert_eq!(h.state().decisions().form("sky"), Some(&gain(2.0)));
    assert!(h.state().target_rect("helios.decisions.sky.gain").is_ok());
    assert!(h.state().target_rect("helios.decisions.sky.record").is_ok());
    assert!(
        h.state_mut()
            .decisions_mut()
            .set_field("sky", "strength", Value::Float(1.0))
            .is_err(),
        "only the answer's fields"
    );
    h.state_mut()
        .decisions_mut()
        .set_field("sky", "gain", Value::Float(3.0))
        .unwrap();
    h.state_mut().decisions_mut().submit("sky").unwrap();
    frames(&mut h);
    let answer = h.state().decisions().book().answer("sky").unwrap().clone();
    assert_eq!(answer.values, gain(3.0));
    assert_eq!(
        answer.decider,
        Decider::Corrected {
            who: "user".into(),
            model: model()
        }
    );
    assert!(h.state().decisions().cards().is_empty());
    until(&mut h, |s| tiles(s) > 0);
}

#[test]
fn the_badge_counts_and_accept_all_above_takes_the_sure_ones() {
    let mut h = harness(shell(&[
        ("sure", Some(0.9)),
        ("unsure", Some(0.5)),
        ("by_hand", None),
    ]));
    let b = badge(&h).expect("the badge shows while decisions wait");
    assert_eq!(b.value, Some(3.0));
    assert_eq!(b.tone, Tone::Warning, "they wait for a person");
    assert!(
        h.state()
            .target_rect("helios.decisions.accept_above")
            .is_ok()
    );
    assert_eq!(h.state().decisions().above(0.8), ["sure"]);

    // Above 80 %: only the sure one.
    let t = h.state().decisions().threshold();
    h.state_mut().decisions_mut().accept_above(t);
    frames(&mut h);
    assert!(h.state().decisions().book().answer("sure").is_some());
    assert!(h.state().decisions().book().answer("unsure").is_none());
    assert_eq!(badge(&h).unwrap().value, Some(2.0));

    // The same through the command, lower.
    h.state_mut()
        .run(
            "decision.acceptAbove",
            json!({ "confidence": 0.4 }),
            Origin::User,
        )
        .unwrap();
    frames(&mut h);
    assert!(h.state().decisions().book().answer("unsure").is_some());
    assert_eq!(badge(&h).unwrap().value, Some(1.0));

    // The one in human mode has no proposal: answered through its form.
    h.state_mut().decisions_mut().correct("by_hand").unwrap();
    assert_eq!(h.state().decisions().form("by_hand"), Some(&gain(1.0)));
    h.state_mut().decisions_mut().submit("by_hand").unwrap();
    frames(&mut h);
    assert_eq!(
        decider(h.state(), "by_hand"),
        Decider::Human { who: "user".into() }
    );
    assert_eq!(h.state().decisions().pending(), 0);
    assert!(badge(&h).is_none(), "nothing waits: no badge");
    until(&mut h, |s| tiles(s) > 0);
}

#[test]
fn an_agents_answer_removes_the_card() {
    let mut h = harness(shell(&[("sky", Some(0.7)), ("ground", Some(0.7))]));
    assert_eq!(h.state().decisions().cards().len(), 2);
    h.state_mut()
        .run(
            "decision.decide",
            json!({ "node": "sky", "values": { "gain": 1.25 } }),
            Origin::Agent("helper".into()),
        )
        .unwrap();
    h.state_mut()
        .run(
            "decision.accept",
            json!({ "node": "ground", "option": 1 }),
            Origin::Agent("helper".into()),
        )
        .unwrap();
    frames(&mut h);
    assert!(h.state().decisions().cards().is_empty());
    assert_eq!(
        decider(h.state(), "sky"),
        Decider::Corrected {
            who: "helper".into(),
            model: model()
        }
    );
    assert_eq!(
        h.state().decisions().book().answer("sky").unwrap().values,
        gain(1.25)
    );
    assert_eq!(
        h.state()
            .decisions()
            .book()
            .answer("ground")
            .unwrap()
            .values,
        gain(1.5),
        "the second option"
    );
    // A value the answer cannot take is refused, nothing recorded.
    let refused = h.state_mut().answer_decision(
        helios_gui::decisions::Request::Accept {
            node: "sky".into(),
            option: 0,
        },
        &Origin::Agent("helper".into()),
    );
    assert!(refused.is_err(), "nothing left to accept");
    until(&mut h, |s| tiles(s) > 0);
}

/// The Decisions panel, as `tests/snapshots/decisions-*.png` keep it
/// (regenerated by the box's `gui-snapshots` job with `test=decisions`):
/// "Accept all above" with its threshold, a sure and an unsure proposal
/// (the model's values, how sure, why, Accept and Correct), and a
/// decision in human mode with its answer form open.
#[test]
fn decisions_snapshots() {
    use crate::shot::Shots as _;
    let mut h = harness(shell(&[
        ("sure", Some(0.9)),
        ("unsure", Some(0.5)),
        ("by_hand", None),
    ]));
    h.state_mut().decisions_mut().correct("by_hand").unwrap();
    frames(&mut h);
    let mut results = egui_kittest::SnapshotResults::new();
    let rect = h.state().target_rect(PANEL).unwrap();
    results.add(h.try_shot_of("decisions-pop-dark-1x", rect));
}

/// A decision's question written while the panels draw (a surface
/// editing the parameter) is on its card in the same pass: the cards
/// follow the graph on `values.changed`, after the darkroom brought it up
/// to the values.
#[test]
fn a_question_written_while_the_panels_draw_is_on_the_card_in_the_same_pass() {
    use std::cell::Cell;
    use std::rc::Rc;

    let mut g = Graph::new();
    let src = g.add_source(
        "source",
        Image::from_fn(Region::sized(64, 48), 4, |_, _, _| 0.2),
    );
    let sky = g
        .add_module("sky", ModuleRef::new(HowBrightFor), &Params::new())
        .unwrap();
    g.connect(src, graph::SOURCE_PORT, sky, "input").unwrap();
    let mut book = Book::new();
    book.declare("sky", Mode::Human);
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_view_source(g, sky, "output").unwrap();
    shell.set_decisions(book).unwrap();
    let armed = Rc::new(Cell::new(None::<f64>));
    let (values, arm) = (shell.values().clone(), armed.clone());
    shell.set_content(PANEL, move |_ui| {
        if let Some(t) = arm.take() {
            values
                .lock()
                .unwrap()
                .set(helios_values::Set::new(
                    "node/sky/target",
                    helios_values::Change::To(Value::Float(t)),
                    Origin::User,
                ))
                .unwrap();
        }
    });
    let mut h = harness(shell);
    let target = |s: &Shell| {
        s.decisions().cards()[0]
            .question
            .get("target")
            .and_then(Value::as_f64)
    };
    assert_eq!(target(h.state()), Some(0.5));
    armed.set(Some(0.8));
    h.step();
    assert_eq!(armed.get(), None, "the panel drew and wrote");
    assert_eq!(
        target(h.state()),
        Some(0.8),
        "the card follows in the pass the question was written in"
    );
}

/// The desktop's node as the Decisions panel reaches it: the library's
/// conflicts it holds, and every command it was asked.
#[derive(Default)]
struct FakeNode {
    conflicts: std::sync::Mutex<Vec<serde_json::Value>>,
    asked: std::sync::Mutex<Vec<(String, serde_json::Value)>>,
}

impl helios_gui::decisions::NodeRunner for FakeNode {
    fn run(&self, command: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let mut conflicts = self.conflicts.lock().unwrap();
        if command != "nodes.conflicts" {
            self.asked
                .lock()
                .unwrap()
                .push((command.to_string(), params.clone()));
        }
        match command {
            "nodes.conflicts" => Ok(json!({ "decisions": conflicts.clone() })),
            "nodes.conflicts.resolve" => {
                conflicts.retain(|c| c["id"] != params["id"]);
                Ok(json!({ "id": params["id"], "kept": params["keep"] }))
            }
            "nodes.conflicts.accept" => {
                let before = conflicts.len();
                conflicts.retain(|c| c["group"] != params["group"]);
                Ok(json!({ "accepted": before - conflicts.len() }))
            }
            other => Err(format!("no command `{other}`")),
        }
    }
}

/// A field conflict as `nodes.conflicts` lists it.
fn conflict(
    id: &str,
    field: &str,
    winner: serde_json::Value,
    other: serde_json::Value,
) -> serde_json::Value {
    json!({
        "id": id, "kind": "field", "key": format!("abc\t{field}"),
        "photo": "abc", "field": field, "group": format!("field:{field}"),
        "winner": { "value": winner, "node": "v-pc", "name": "PC", "at": 200 },
        "other": { "value": other, "node": "v-nas", "name": "NAS", "at": 100 },
        "default": "winner",
    })
}

/// Steps frames until `done` holds, at most a few seconds: the conflicts
/// are read on a thread of their own.
fn until_seen(h: &mut Harness<'_, Shell>, done: impl Fn(&Harness<'_, Shell>) -> bool) {
    for _ in 0..200 {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never got there");
}

/// The library's conflicts are decisions in the Decisions panel, read
/// from the desktop's node: a card each ("Rating: 5 on PC, 2 on NAS"),
/// keep the winner or the other side (`nodes.conflicts.resolve`), and
/// keep the latest for a whole group (`nodes.conflicts.accept`). Clicked
/// through AccessKit, as a screen reader would.
#[test]
fn library_conflicts_are_cards_kept_one_by_one_or_by_group() {
    let node = std::sync::Arc::new(FakeNode::default());
    *node.conflicts.lock().unwrap() = vec![
        conflict("c1", "rating", json!(5), json!(2)),
        conflict("c2", "rating", json!(4), json!(1)),
        conflict("c3", "title", json!("Dawn"), json!("Sunrise")),
    ];
    let mut h = harness(Shell::new(helios_panels(), None));
    h.state_mut().set_decision_node(node.clone());
    until_seen(&mut h, |h| {
        h.query_by_label("Rating: 5 on PC, 2 on NAS").is_some()
    });
    assert!(
        h.query_by_label("Title: Dawn on PC, Sunrise on NAS")
            .is_some()
    );
    assert_eq!(h.state().decisions().pending(), 3);
    // The status line counts at its next frame.
    frames(&mut h);
    let b = badge(&h).expect("the status badge counts the conflicts");
    assert_eq!(b.value, Some(3.0));

    // Keep the other side of the title: the resolve is asked, the card goes.
    h.get_by_label("Keep Sunrise (NAS)").click();
    until_seen(&mut h, |h| {
        h.query_by_label("Title: Dawn on PC, Sunrise on NAS")
            .is_none()
    });
    assert_eq!(
        node.asked.lock().unwrap().as_slice(),
        [(
            "nodes.conflicts.resolve".to_string(),
            json!({ "id": "c3", "keep": "other" })
        )]
    );

    // Keep the latest for every rating conflict: one ask, both cards go.
    h.get_by_label("Keep the latest for all 2 Rating conflicts")
        .click();
    until_seen(&mut h, |h| {
        h.query_by_label("Rating: 5 on PC, 2 on NAS").is_none()
            && h.query_by_label("Rating: 4 on PC, 1 on NAS").is_none()
    });
    assert_eq!(
        node.asked.lock().unwrap()[1],
        (
            "nodes.conflicts.accept".to_string(),
            json!({ "group": "field:rating" })
        )
    );
    assert!(h.state().decisions().conflicts().is_empty());
    assert!(node.conflicts.lock().unwrap().is_empty());
    until_seen(&mut h, |h| {
        h.query_by_label_contains("No decision waiting").is_some()
    });
}
