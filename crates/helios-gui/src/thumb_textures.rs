//! The grids' thumbnail textures, within a budget: the cells drawn hold
//! theirs; beyond the budget, those drawn longest ago are freed, and asked
//! again (from the disk cache) when their cells come back.
//!
//! Each picture keeps the pixels it came as beside its texture
//! ([`Turnable`]): a photo turned (Rotate Left or Right, its undo) shows
//! turned at the next frame, its pixels turned again into the same
//! texture, nothing read or fetched again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use egui::{ColorImage, TextureHandle};

/// A picture's texture, uploaded turned by its photo's quarter turns,
/// with the pixels it came as (unturned): a new turn uploads them turned
/// again into the same texture (its id kept, so whatever draws it draws
/// it turned), nothing decoded or fetched again.
pub struct Turnable {
    texture: TextureHandle,
    /// As it came; none for a picture never turned (a placeholder).
    pixels: Option<ColorImage>,
    /// The quarter turns clockwise it is uploaded at.
    turns: u8,
}

impl Turnable {
    /// `pixels`, as they came, uploaded turned `turns` quarters clockwise.
    pub fn load(ctx: &egui::Context, name: String, pixels: ColorImage, turns: u8) -> Self {
        let texture = ctx.load_texture(
            name,
            crate::library::turned(pixels.clone(), turns),
            egui::TextureOptions::LINEAR,
        );
        Turnable {
            texture,
            pixels: Some(pixels),
            turns: turns % 4,
        }
    }

    /// A texture that never turns (a placeholder: the file type's sign).
    pub fn fixed(texture: TextureHandle) -> Self {
        Turnable {
            texture,
            pixels: None,
            turns: 0,
        }
    }

    pub fn texture(&self) -> &TextureHandle {
        &self.texture
    }

    /// Shown turned `turns` quarters clockwise: its pixels uploaded
    /// turned into the same texture, when they differ from those shown.
    /// Whether it could (a fixed texture cannot).
    pub fn turn(&mut self, turns: u8) -> bool {
        let Some(pixels) = &self.pixels else {
            return false;
        };
        let turns = turns % 4;
        if turns != self.turns {
            self.texture.set(
                crate::library::turned(pixels.clone(), turns),
                egui::TextureOptions::LINEAR,
            );
            self.turns = turns;
        }
        true
    }

    /// The quarter turns clockwise it shows.
    pub fn turns(&self) -> u8 {
        self.turns
    }
}

/// The setting that limits the thumbnails' textures, in MiB.
pub const BUDGET_SETTING: &str = "system.cache.textures";

/// The textures' default budget: 512 MiB.
pub const DEFAULT_BUDGET: u64 = 512 * 1024 * 1024;

/// A window's pass: egui counts passes in each window apart, while every
/// window draws from the one [`Resident`] store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    pub window: egui::ViewportId,
    /// The window's pass (`cumulative_pass_nr`).
    pub nr: u64,
}

impl Pass {
    /// The pass `ctx` runs: its window's, numbered as that window counts.
    pub fn of(ctx: &egui::Context) -> Self {
        Pass {
            window: ctx.viewport_id(),
            nr: ctx.cumulative_pass_nr(),
        }
    }
}

/// When a texture was last drawn, or arrived.
#[derive(Default)]
struct Seen {
    /// On one clock for all windows, ticking at each window's pass: what
    /// was drawn longest ago, in any window, is freed first.
    tick: u64,
    /// The last pass of each window that drew it (its pass numbers only
    /// compare with its own).
    passes: Vec<Pass>,
}

/// Whether `pass` is the last one its window ran, or the one it runs:
/// `now`, the window's pass (`cumulative_pass_nr_for`: the one it runs,
/// or the next between its passes; 0 once it is gone).
fn is_last(pass: Pass, now: u64) -> bool {
    pass.nr <= now && now <= pass.nr + 1
}

/// The textures held, by image id.
pub struct Resident {
    textures: HashMap<String, Turnable>,
    /// The bytes of each texture held for one image alone (a
    /// placeholder's texture is shared: not counted, never freed).
    sizes: HashMap<String, u64>,
    bytes: u64,
    budget: u64,
    /// When each texture was last drawn, or arrived.
    seen: RefCell<HashMap<String, Seen>>,
    /// The pass drawing now, and its number on [`Seen::tick`]'s clock.
    clock: Cell<(Option<Pass>, u64)>,
    /// The images drawn this pass with no texture, in the order drawn.
    missing: RefCell<Vec<String>>,
    /// The last pass of each window that drew an image with no texture:
    /// its texture, when it comes (received by whichever window drains
    /// the arrivals), is kept for those windows' next pass.
    wanted: RefCell<HashMap<String, Vec<Pass>>>,
    /// Asked of the pool, not arrived yet.
    requested: HashSet<String>,
}

impl Default for Resident {
    fn default() -> Self {
        Resident {
            textures: HashMap::new(),
            sizes: HashMap::new(),
            bytes: 0,
            budget: DEFAULT_BUDGET,
            seen: RefCell::default(),
            clock: Cell::new((None, 0)),
            missing: RefCell::default(),
            wanted: RefCell::default(),
            requested: HashSet::new(),
        }
    }
}

impl Resident {
    /// The budget, in bytes.
    pub fn budget(&self) -> u64 {
        self.budget
    }

    pub fn set_budget(&mut self, bytes: u64) {
        self.budget = bytes;
    }

    /// The texture of an image, for a cell drawn at `pass`: marked seen
    /// in its window; none is noted as missing (to ask for it).
    pub fn draw(&self, id: &str, pass: Pass) -> Option<&TextureHandle> {
        let t = self.textures.get(id).map(Turnable::texture);
        if t.is_some() {
            let tick = self.tick(pass);
            if let Some(s) = self.seen.borrow_mut().get_mut(id) {
                s.mark(pass, tick);
            }
        } else {
            self.missing.borrow_mut().push(id.to_string());
            mark(
                self.wanted.borrow_mut().entry(id.to_string()).or_default(),
                pass,
            );
        }
        t
    }

    pub fn get(&self, id: &str) -> Option<&TextureHandle> {
        self.textures.get(id).map(Turnable::texture)
    }

    /// Shows an image's texture turned `turns` quarters clockwise, from
    /// the pixels it came as. Whether it is shown so now: none held, or a
    /// placeholder, is `false` (a placeholder never turns).
    pub fn turn(&mut self, id: &str, turns: u8) -> bool {
        self.textures.get_mut(id).is_some_and(|t| t.turn(turns))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.textures.contains_key(id)
    }

    /// Whether a thumbnail of `bytes` that arrived is kept: one asked for
    /// always is, another only within the budget.
    pub fn accepts(&self, id: &str, bytes: u64) -> bool {
        self.requested.contains(id) || self.bytes + bytes <= self.budget
    }

    /// Holds an image's texture (`shared`: a placeholder's), seen at
    /// `pass`. Its pixels, kept to be turned, are not counted: they are
    /// as many as the textures held, freed with them.
    pub fn insert(&mut self, id: String, texture: Turnable, shared: bool, pass: Pass) {
        self.requested.remove(&id);
        if let Some(old) = self.sizes.remove(&id) {
            self.bytes -= old;
        }
        if !shared {
            let bytes = texture.texture().byte_size() as u64;
            self.sizes.insert(id.clone(), bytes);
            self.bytes += bytes;
        }
        let tick = self.tick(pass);
        let mut seen = self.seen.borrow_mut();
        let s = seen.entry(id.clone()).or_default();
        // The windows that drew it waiting keep it until they draw it.
        for p in self.wanted.borrow_mut().remove(&id).unwrap_or_default() {
            mark(&mut s.passes, p);
        }
        s.mark(pass, tick);
        drop(seen);
        self.textures.insert(id, texture);
    }

    /// Drops an image's texture (its picture changed): asked again when
    /// its cell is drawn.
    pub fn forget(&mut self, id: &str) {
        if let Some(bytes) = self.sizes.remove(id) {
            self.bytes -= bytes;
        }
        self.textures.remove(id);
        self.seen.borrow_mut().remove(id);
        self.wanted.borrow_mut().remove(id);
        self.requested.remove(id);
    }

    /// An arrival not kept: no longer waited for.
    pub fn dropped(&mut self, id: &str) {
        self.requested.remove(id);
        self.wanted.borrow_mut().remove(id);
    }

    /// The images drawn without a texture since the last call, not asked
    /// for yet, in the order drawn; they are marked asked.
    pub fn take_missing(&mut self) -> Vec<String> {
        let drawn = std::mem::take(&mut *self.missing.borrow_mut());
        self.ask(drawn)
    }

    /// Of `ids`, those with no texture and not asked for yet, in order;
    /// they are marked asked.
    pub fn ask(&mut self, ids: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut out = Vec::new();
        for id in ids {
            if !self.textures.contains_key(&id) && self.requested.insert(id.clone()) {
                out.push(id);
            }
        }
        out
    }

    /// Forgets what was asked (a new pool replaces the last).
    pub fn clear_requests(&mut self) {
        self.requested.clear();
    }

    /// Frees textures, drawn longest ago first, until the budget is kept;
    /// never one a window drew at its last pass (the cells in view, in
    /// any window), `now` giving each window's pass: the one it runs, or
    /// the next for a window between passes (`cumulative_pass_nr_for`,
    /// 0 once it is gone). Pass numbers are compared within a window
    /// alone: egui counts them apart, and a window repainting often
    /// would else free what an idle window still shows.
    /// How many were freed.
    pub fn evict(&mut self, now: impl Fn(egui::ViewportId) -> u64) -> usize {
        // The windows that drew an image waiting, past that pass, or gone.
        self.wanted.borrow_mut().retain(|_, passes| {
            passes.retain(|p| is_last(*p, now(p.window)));
            !passes.is_empty()
        });
        if self.bytes <= self.budget {
            return 0;
        }
        let mut order: Vec<(u64, String)> = {
            let mut seen = self.seen.borrow_mut();
            self.sizes
                .keys()
                .filter_map(|id| match seen.get_mut(id) {
                    Some(s) => {
                        // A window past that pass, or gone, no longer
                        // draws it.
                        s.passes.retain(|p| is_last(*p, now(p.window)));
                        s.passes.is_empty().then(|| (s.tick, id.clone()))
                    }
                    None => Some((0, id.clone())),
                })
                .collect()
        };
        order.sort_unstable();
        let mut freed = 0;
        for (_, id) in order {
            if self.bytes <= self.budget {
                break;
            }
            if let Some(b) = self.sizes.remove(&id) {
                self.bytes -= b;
            }
            self.textures.remove(&id);
            self.seen.borrow_mut().remove(&id);
            freed += 1;
        }
        freed
    }

    /// `pass`'s number on the clock shared by every window: one more than
    /// the last when it is another pass than the last drawn.
    fn tick(&self, pass: Pass) -> u64 {
        let (last, tick) = self.clock.get();
        if last == Some(pass) {
            return tick;
        }
        self.clock.set((Some(pass), tick + 1));
        tick + 1
    }

    /// The textures held for one image alone, and their bytes.
    pub fn usage(&self) -> (usize, u64) {
        (self.sizes.len(), self.bytes)
    }

    /// Whether this image's texture is one of `shared` (a placeholder).
    pub fn is_shared(&self, id: &str) -> bool {
        self.textures.contains_key(id) && !self.sizes.contains_key(id)
    }
}

impl Seen {
    /// Drawn at `pass`, `tick` on the shared clock.
    fn mark(&mut self, pass: Pass, tick: u64) {
        self.tick = tick;
        mark(&mut self.passes, pass);
    }
}

/// `pass` as its window's last in `passes`.
fn mark(passes: &mut Vec<Pass>, pass: Pass) {
    match passes.iter_mut().find(|p| p.window == pass.window) {
        Some(p) => p.nr = pass.nr,
        None => passes.push(pass),
    }
}

/// The textures' budget, in bytes, from the resolved settings (a machine
/// setting: the machine's layer, or `--set`).
pub fn budget(settings: &crate::config::Settings) -> u64 {
    settings.mib(BUDGET_SETTING)
}
