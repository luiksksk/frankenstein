//! Darner's F1 Picture and Screen effects rows that the base's menu did not
//! have (the rows themselves are `super::extra::STARTS` entries, placed by
//! `super::look::LAYOUT`): the PRESETS row, the rows that act at once
//! (SHARPENER, TEXTURE LOD BIAS), the names of the PC's cards for the GPU row,
//! and the rows whose feature this build does not have, shown dimmed.
//!
//! PRESETS (Darner's `PRESETS`, `host/menu.rs`): a preset sets the rows it
//! names at once. Left and right show a preset, Enter applies it (as in
//! Darner: a preset never changes the picture rows unseen); a row changed
//! by hand afterwards makes it CUSTOM again. Darner's preset rows map onto
//! the base's own: the console, the resolution (Series X 2560x1440 or
//! 3840x2160, Series S 1920x1080), DLSS's mode as the upscaler's mode
//! (DLAA as native), and texture quality as the base's texture detail. Its
//! ray tracing and light rows are the rows other parts of the menu have for
//! the same switches (`SUSPECT_NATIVE_MENU_RT`, `SUSPECT_NATIVE_AMBIENT`,
//! `SUSPECT_NATIVE_AMBIENT_SPECULAR`, `SUSPECT_NATIVE_AMBIENT_AIR`), each set where there is
//! one with that value; repainted textures is not in this build (below).

use std::sync::Mutex;

use super::State;
use super::extra::{self, STARTS};
use super::menu;

/// The PRESETS row's key, a `STARTS` entry.
pub(super) const PRESET: &str = "picture_preset";

/// The presets in the row's order (after CUSTOM), from the most frames to
/// the best picture, as Darner's `PRESETS`: console, Series X resolution,
/// Series S scene height, DLSS mode, ray tracing, light estimate,
/// reflection estimate, fog cap, repainted textures, texture quality.
#[rustfmt::skip]
const PRESETS: &[(&str, Preset)] = &[
    // (Ours: what "ultra" has, and less to draw: [`LIGHT`].)
    ("light", Preset { series_s: true, x_res: "1080to1440", s_res: "540", dlss: "performance", rt: "off", ambient: "", specular: "", air: "", painted: "", textures: "low" }),
    ("ultra", Preset { series_s: true, x_res: "1080to1440", s_res: "540", dlss: "performance", rt: "off", ambient: "", specular: "", air: "", painted: "", textures: "low" }),
    ("low", Preset { series_s: true, x_res: "1080to1440", s_res: "540", dlss: "performance", rt: "off", ambient: "0.8", specular: "1", air: "1", painted: "", textures: "half" }),
    ("medium", Preset { series_s: true, x_res: "1080to1440", s_res: "720", dlss: "quality", rt: "off", ambient: "0.8", specular: "1", air: "1", painted: "", textures: "half" }),
    // (Ours: what "high" has, at 1920x1080. Hardly another picture than "medium", which is faster.)
    ("mediumhigh", Preset { series_s: false, x_res: "1080", s_res: "720", dlss: "quality", rt: "off", ambient: "0.8", specular: "1", air: "1", painted: "", textures: "medium" }),
    ("high", Preset { series_s: false, x_res: "1080to1440", s_res: "720", dlss: "quality", rt: "off", ambient: "0.8", specular: "1", air: "1", painted: "", textures: "medium" }),
    ("veryhigh", Preset { series_s: false, x_res: "1440", s_res: "720", dlss: "dlaa", rt: "software", ambient: "0.8", specular: "1", air: "1", painted: "", textures: "" }),
    ("max", Preset { series_s: false, x_res: "4k", s_res: "720", dlss: "dlaa", rt: "hardware", ambient: "0.8", specular: "1", air: "1", painted: "4", textures: "" }),
];

/// What "light" sets besides, for old cards and processors: the world's details end nearer, small objects sooner, and fewer people and vehicles are about.
/// No other preset has these rows, so the next one puts back what they were before ([`LIGHT_BEFORE`]).
pub(super) const LIGHT: [(&str, &str); 3] = [("draw_distance", "40%"), ("crowd_density", "40%"), ("traffic_density", "40%")];
/// In the menu's own file: the rows "light" changed, each with what it was before (`crowd_density:default,draw_distance:80%`).
pub(super) const LIGHT_BEFORE: &str = "light_before";

/// The rows in [`LIGHT_BEFORE`]'s value with what "light" set and what was before. What is no such row is left out.
fn before_light(kept: &str) -> Vec<(&'static str, &'static str, String)> {
    let rows = kept.split(',').filter_map(|row| row.split_once(':'));
    rows.filter_map(|(key, was)| LIGHT.iter().find(|(k, _)| *k == key).map(|&(k, v)| (k, v, was.to_owned()))).collect()
}

/// One of Darner's presets, by its own values.
#[derive(Clone, Copy, Debug)]
struct Preset {
    series_s: bool,
    x_res: &'static str,
    s_res: &'static str,
    dlss: &'static str,
    rt: &'static str,
    ambient: &'static str,
    specular: &'static str,
    air: &'static str,
    #[allow(dead_code)]
    painted: &'static str,
    textures: &'static str,
}

/// What a preset sets in this menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Set {
    /// The console of the next start (true: Series S).
    Console(bool),
    /// A title or layer option, by its key, to the choice of this text
    /// (`default`: the option's default).
    Opt(&'static str, &'static str),
    /// The start row whose variable this is, to this value.
    Start(&'static str, &'static str),
}

impl Preset {
    fn sets(&self) -> Vec<Set> {
        let resolution = if self.series_s {
            "1920x1080"
        } else if self.x_res == "4k" {
            "3840x2160"
        } else if self.x_res == "1080" {
            "1920x1080"
        } else {
            "2560x1440"
        };
        // Series S: the scene's height is DLSS's mode (Darner's `S_MODES`).
        let dlss = if self.series_s {
            match self.s_res {
                "540" => "performance",
                "626" => "balanced",
                "360" => "ultraperformance",
                _ => "quality",
            }
        } else {
            self.dlss
        };
        let mode = match dlss {
            "dlaa" => "native",
            "ultraperformance" => "ultra performance",
            other => other,
        };
        // Darner's texture quality as the base's texture detail: half and
        // medium a level down, low two, full and high as they come.
        let detail = match self.textures {
            "low" => "2 levels down",
            "half" | "medium" => "1 level down",
            _ => "default",
        };
        vec![
            Set::Console(self.series_s),
            Set::Opt("resolution", resolution),
            Set::Opt("upscaler_mode", mode),
            Set::Opt("texture_detail", detail),
            Set::Start("SUSPECT_NATIVE_MENU_RT", self.rt),
            Set::Start("SUSPECT_NATIVE_AMBIENT", self.ambient),
            Set::Start("SUSPECT_NATIVE_AMBIENT_SPECULAR", self.specular),
            Set::Start("SUSPECT_NATIVE_AMBIENT_AIR", self.air),
        ]
    }
}

/// All that preset `name` sets.
fn sets_of(name: &str, preset: &Preset) -> Vec<Set> {
    let light = LIGHT.iter().filter(|_| name == "light").map(|&(key, text)| Set::Opt(key, text));
    preset.sets().into_iter().chain(light).collect()
}

/// Before "light" is applied: keeps what its own rows are now. Those that already are as it wants them stay as they were kept, or the player's.
fn keep_before_light(s: &mut State) {
    let old = before_light(&menu::value(s, LIGHT_BEFORE).unwrap_or_default());
    let rows = LIGHT.iter().filter_map(|&(key, text)| {
        let was = match holds(s, &Set::Opt(key, text))? {
            true => old.iter().find(|(k, ..)| *k == key)?.2.clone(),
            false => s.opts.iter().find(|o| o.def.key == key).map(|o| o.wanted.map_or("default", |i| o.def.choices[i].text).to_owned())?,
        };
        Some(format!("{key}:{was}"))
    });
    let rows: Vec<String> = rows.collect();
    menu::set_value(s, LIGHT_BEFORE, (!rows.is_empty()).then(|| rows.join(",")).as_deref());
}

/// Before another preset is applied: what "light" changed is as before again. A row the player has changed since is not touched.
// ponytail: one changed and then put back by hand to just what "light" has counts as "light"'s; if somebody minds, `menu::change` has to forget it.
fn undo_light(s: &mut State) {
    let Some(kept) = menu::value(s, LIGHT_BEFORE) else { return };
    for (key, text, was) in before_light(&kept) {
        if holds(s, &Set::Opt(key, text)) == Some(true)
            && let Some(o) = s.opts.iter().position(|o| o.def.key == key)
            && let Some(pick) = super::parse(s.opts[o].def, &was)
        {
            menu::change(s, o, pick);
        }
    }
    menu::set_value(s, LIGHT_BEFORE, None);
}

/// The start row of variable `var` and the index of `value` among its
/// values, if the menu has that row with that value.
fn start_of(var: &str, value: &str) -> Option<(usize, usize)> {
    let i = STARTS.iter().position(|o| o.first == Some(var))?;
    Some((i, STARTS[i].values.iter().position(|(v, _)| *v == value)?))
}

/// Whether `set` holds now; `None` where it cannot be set here (a value
/// the environment or the command line fixes, or no such row).
fn holds(s: &State, set: &Set) -> Option<bool> {
    match *set {
        Set::Console(series_s) => (!menu::console_fixed()).then(|| menu::series_s(s) == series_s),
        Set::Opt(key, text) => {
            let o = s.opts.iter().position(|o| o.def.key == key)?;
            let opt = &s.opts[o];
            if opt.env.is_some() {
                return None;
            }
            if !opt.ready {
                return None;
            }
            Some(opt.wanted == super::parse(opt.def, text)?)
        }
        Set::Start(var, value) => {
            let (i, at) = start_of(var, value)?;
            (!extra::fixed(i) && super::base::ready::start(STARTS[i].key)).then(|| extra::current(s, i) == at)
        }
    }
}

fn apply(s: &mut State, set: &Set) {
    if holds(s, set) != Some(false) {
        return;
    }
    match *set {
        Set::Console(_) => menu::switch_console(s),
        Set::Opt(key, text) => {
            if let Some(o) = s.opts.iter().position(|o| o.def.key == key)
                && let Some(pick) = super::parse(s.opts[o].def, text)
            {
                menu::change(s, o, pick);
            }
        }
        Set::Start(var, value) => {
            if let Some((i, at)) = start_of(var, value) {
                extra::set(s, i, at);
            }
        }
    }
}

/// The preset shown but not applied yet (left and right on the row), by
/// its index in the row's values.
static PENDING: Mutex<Option<usize>> = Mutex::new(None);

pub(super) fn pending() -> Option<usize> {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn set_pending(to: Option<usize>) {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = to;
}

/// The row's value (an index into its values) for start row `i`: for
/// PRESETS the preset shown, else the one applied while all of its rows
/// still hold (else CUSTOM); for any other row its kept value.
pub(super) fn current(s: &State, i: usize) -> usize {
    if STARTS[i].key != PRESET {
        return extra::current(s, i);
    }
    if let Some(p) = pending() {
        return p;
    }
    let kept = extra::current(s, i);
    let Some((name, preset)) = STARTS[i].values.get(kept).and_then(|(v, _)| PRESETS.iter().find(|(n, _)| n == v)) else {
        return 0;
    };
    if sets_of(name, preset).iter().all(|set| holds(s, set) != Some(false)) { kept } else { 0 }
}

/// Whether start row `i` is PRESETS.
pub(super) fn is_preset(i: usize) -> bool {
    STARTS[i].key == PRESET
}

/// Left or right on PRESETS: the preset before or after the one shown,
/// not applied yet. Its note asks for Enter.
pub(super) fn step_preset(s: &mut State, i: usize, back: bool) {
    let n = STARTS[i].values.len();
    let now = current(s, i);
    set_pending(Some(if back { (now + n - 1) % n } else { (now + 1) % n }));
    s.menu.note = Some(crate::panels::f1::base::core::i18n::text("look.start.picture_preset.ask").to_owned());
}

/// Enter on PRESETS: the preset shown is applied (CUSTOM: nothing changes).
pub(super) fn apply_preset(s: &mut State, i: usize, at: usize) {
    set_pending(None);
    let Some(&(name, _)) = STARTS[i].values.get(at) else { return };
    extra::set(s, i, at);
    let Some((_, preset)) = PRESETS.iter().find(|(n, _)| *n == name) else {
        return;
    };
    match name {
        "light" => keep_before_light(s),
        _ => undo_light(s),
    }
    for set in sets_of(name, preset) {
        apply(s, &set);
    }
    tracing::info!("settings       menu: preset {name} applied");
    s.menu.note = Some(crate::panels::f1::base::core::i18n::text("look.start.picture_preset.done").to_owned());
}

/// Space on PRESETS: the preset shown goes back to the one in use.
pub(super) fn reset_preset(s: &mut State) {
    set_pending(None);
    s.menu.note = None;
}

/// Start row `key` was set to `value`: the rows that act at once in Darner
/// do so here too.
pub(super) fn after_set(key: &str, value: &str) {
    match key {
        "sharpener" => crate::panels::f1::base::gpu::sharpen::set_sharpener(value),
        "mip_bias" => crate::panels::f1::base::gpu::mip_bias::set(value),
        _ => {}
    }
}

/// Whether start row `key` acts at once (no "at the next start" note).
pub(super) fn live(key: &str) -> bool {
    matches!(key, "sharpener" | "mip_bias" | "picture_preset")
}

/// The name a start row's value is shown by: for the GPU row's cards, the
/// card's name (`crate::panels::f1::base::gpu::adapter::cards`), else the value's own.
pub(super) fn value_name(key: &str, value: &str, name: &'static str) -> String {
    if key == "adapter"
        && let Some(n) = value.strip_prefix('#').and_then(|n| n.parse::<usize>().ok())
    {
        return match crate::panels::f1::base::gpu::adapter::cards().get(n.wrapping_sub(1)) {
            Some(card) => card.clone(),
            None => crate::panels::f1::base::core::i18n::format("look.start.adapter.none", &[&n]),
        };
    }
    extra::name(name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_light_has_less_to_draw_and_every_row_of_it_can_be_chosen() {
        for (name, preset) in PRESETS {
            let own = sets_of(name, preset).iter().filter(|set| matches!(set, Set::Opt(key, _) if LIGHT.iter().any(|(k, _)| k == key))).count();
            assert_eq!(own, if *name == "light" { LIGHT.len() } else { 0 }, "{name}");
            assert!(STARTS.iter().any(|o| o.key == PRESET && o.values.iter().any(|(v, _)| v == name)), "{name} is not in the menu");
        }
        for (key, text) in LIGHT {
            let def = super::super::SETTINGS.iter().find(|d| d.key == key).unwrap();
            assert!(super::super::parse(def, text).is_some_and(|pick| pick.is_some()), "{key} has no {text}");
        }
    }

    #[test]
    fn what_was_before_light_is_read_back() {
        let kept = before_light("crowd_density:default,draw_distance:80%,upscaler:off,nothing");
        assert_eq!(kept, [("crowd_density", "40%", "default".to_owned()), ("draw_distance", "40%", "80%".to_owned())]);
        assert!(before_light("").is_empty());
    }
}
