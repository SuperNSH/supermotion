use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Exception, FromJs, Function, Persistent, Runtime, convert::Coerced,
    prelude::Func,
};
use serde_json::{Value, json};

use super::{
    json::{Object, name_of},
    value::{PathValue, Track, path_track_of, vec_track_of},
};

pub(super) const PROPERTY_ID: &str = "$id";
const PROPERTY_KIND: &str = "$kind";
const PRELUDE: &str = include_str!("expression.js");
const MEMORY_LIMIT: usize = 128 << 20;
const STACK_LIMIT: usize = 512 << 10;
const CHECKS_PER_VALUE: u32 = 2_000;
const STEPS_PER_CHECK: u32 = 10_000;
const HELD_ENGINES: usize = 4;

enum Raw {
    Numbers(Track<Vec<f64>>),
    Orientation(Track<Vec<f64>>),
    Path(Track<PathValue>),
    Text,
}

struct Entry {
    label: String,
    raw: Raw,
}

pub(super) struct Program {
    key: u64,
    json: String,
    entries: BTreeMap<u32, Entry>,
}

#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub(super) text_index: f64,
    pub(super) text_total: f64,
    pub(super) selector_value: f64,
}

const NO_SCOPE: Scope = Scope { text_index: -1.0, text_total: -1.0, selector_value: 0.0 };

fn has_expression(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(has_expression),
        Value::Object(object) => {
            object.get("x").and_then(Value::as_str).is_some_and(|source| !source.trim().is_empty())
                || object.values().any(has_expression)
        }
        _ => false,
    }
}

fn raw_of(prop: &Object, label: &str, is_orientation: bool) -> Result<Option<Raw>, String> {
    let Some(k) = prop.get("k") else {
        return Ok(None);
    };
    let first = k.as_array().map_or(Some(k), |list| list.first());
    let value = first.map(|first| first.get("s").or_else(|| first.get("e")).unwrap_or(first));
    let shape = value.map(|value| value.as_array().and_then(|list| list.first()).unwrap_or(value));
    Ok(match shape {
        Some(Value::Number(_)) => {
            let track = vec_track_of(prop, label)?;
            Some(if is_orientation { Raw::Orientation(track) } else { Raw::Numbers(track) })
        }
        Some(Value::Object(shape)) if shape.contains_key("v") => Some(Raw::Path(path_track_of(prop, label)?)),
        Some(Value::Object(shape)) if shape.contains_key("t") => Some(Raw::Text),
        _ => None,
    })
}

fn property_name(key: &str) -> &str {
    match key {
        "a" => "anchor point",
        "p" => "position",
        "s" => "scale or size",
        "r" | "rz" => "rotation",
        "rx" => "x rotation",
        "ry" => "y rotation",
        "or" => "orientation",
        "o" => "opacity",
        "tm" => "time remap",
        "c" => "colour",
        "w" => "width",
        "ks" | "pt" => "path",
        "d" => "text",
        "v" => "value",
        other => other,
    }
}

struct Numbering {
    entries: BTreeMap<u32, Entry>,
}

impl Numbering {
    fn visit(&mut self, value: &mut Value, label: &str, key: &str, in_transform: bool) -> Result<(), String> {
        match value {
            Value::Array(items) => {
                for item in items {
                    self.visit(item, label, key, false)?;
                }
            }
            Value::Object(object) => {
                let named = name_of(object, "");
                let own = if named.is_empty() { label.to_owned() } else { format!("{label} {named:?}") };
                let what = format!("{own} {}", property_name(key));
                if let Some(raw) = raw_of(object, &what, in_transform && key == "or")? {
                    let id = self.entries.len() as u32;
                    let kind = match raw {
                        Raw::Numbers(_) | Raw::Orientation(_) => "numbers",
                        Raw::Path(_) => "path",
                        Raw::Text => "text",
                    };
                    self.entries.insert(id, Entry { label: what, raw });
                    object.insert(PROPERTY_ID.to_owned(), json!(id));
                    object.insert(PROPERTY_KIND.to_owned(), json!(kind));
                    return Ok(());
                }
                let child_in_transform = key == "ks";
                for (child_key, child) in object.iter_mut() {
                    self.visit(child, &own, child_key, child_in_transform)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn without_samples(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(without_samples).collect()),
        Value::Object(object) => {
            let sampled =
                object.contains_key(PROPERTY_ID) && object.get(PROPERTY_KIND).and_then(Value::as_str) != Some("text");
            let kept = object.iter().filter(|(key, _)| !(sampled && *key == "k"));
            Value::Object(kept.map(|(key, value)| (key.clone(), without_samples(value))).collect())
        }
        other => other.clone(),
    }
}

impl Program {
    pub(super) fn of(root: &mut Object) -> Result<Option<Arc<Self>>, String> {
        let layers = |root: &Object| -> Vec<Value> {
            let assets = root.get("assets").and_then(Value::as_array).into_iter().flatten();
            root.get("layers").into_iter().chain(assets.filter_map(|asset| asset.get("layers"))).cloned().collect()
        };
        if !layers(root).iter().any(has_expression) {
            return Ok(None);
        }
        let mut numbering = Numbering { entries: BTreeMap::new() };
        let mut number = |list: &mut Value| -> Result<(), String> {
            for layer in list.as_array_mut().into_iter().flatten() {
                numbering.visit(layer, "layer", "", false)?;
            }
            Ok(())
        };
        if let Some(list) = root.get_mut("layers") {
            number(list)?;
        }
        for asset in root.get_mut("assets").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(list) = asset.get_mut("layers") {
                number(list)?;
            }
        }
        let shown = root.iter().filter(|(key, _)| !matches!(key.as_str(), "chars" | "fonts" | "slots"));
        let mut shown: Object = shown.map(|(key, value)| (key.clone(), without_samples(value))).collect();
        for asset in shown.get_mut("assets").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(asset) = asset.as_object_mut() {
                asset.remove("p");
            }
        }
        static NEXT_KEY: AtomicU64 = AtomicU64::new(0);
        Ok(Some(Arc::new(Self {
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            json: Value::Object(shown).to_string(),
            entries: numbering.entries,
        })))
    }

    pub(super) fn vector(self: &Arc<Self>, id: u32, time: f64) -> Result<Vec<f64>, String> {
        self.evaluate(id, time, NO_SCOPE)
    }

    pub(super) fn selector(self: &Arc<Self>, id: u32, time: f64, scope: Scope) -> Result<Vec<f64>, String> {
        self.evaluate(id, time, scope)
    }

    pub(super) fn text(self: &Arc<Self>, id: u32, time: f64) -> Result<String, String> {
        self.evaluate(id, time, NO_SCOPE)
    }

    pub(super) fn path(self: &Arc<Self>, id: u32, time: f64) -> Result<PathValue, String> {
        let flat: Vec<Vec<f64>> = self.evaluate(id, time, NO_SCOPE)?;
        let [closed, v, i, o] = <[Vec<f64>; 4]>::try_from(flat).map_err(|_| self.wrap(id, "it gives no path"))?;
        let points =
            |list: Vec<f64>| -> Vec<[f64; 2]> { list.as_chunks::<2>().0.iter().map(|p| [p[0], p[1]]).collect() };
        if v.len() % 2 != 0 || i.len() != v.len() || o.len() != v.len() {
            return Err(self.wrap(id, "it gives a path with points and tangents of different lengths"));
        }
        if [&v, &i, &o].into_iter().flatten().any(|value| !value.is_finite()) {
            return Err(self.wrap(id, "it gives a path with a point that is not a number"));
        }
        Ok(PathValue { closed: closed.first() == Some(&1.0), v: points(v), i: points(i), o: points(o) })
    }

    fn wrap(&self, id: u32, message: &str) -> String {
        let label = self.entries.get(&id).map_or("property", |entry| entry.label.as_str());
        format!("Lottie: {label} has an expression that failed: {message}")
    }

    fn evaluate<T>(self: &Arc<Self>, id: u32, time: f64, scope: Scope) -> Result<T, String>
    where
        T: for<'js> FromJs<'js>,
    {
        thread_local! {
            static ENGINES: RefCell<Vec<Engine>> = const { RefCell::new(Vec::new()) };
        }
        ENGINES.with_borrow_mut(|engines| {
            match engines.iter().position(|engine| engine.key == self.key) {
                Some(index) => engines[index..].rotate_left(1),
                None => {
                    if engines.len() >= HELD_ENGINES {
                        engines.remove(0);
                    }
                    engines.push(
                        Engine::start(self).map_err(|error| format!("Lottie: expressions cannot start: {error}"))?,
                    );
                }
            }
            let engine = &engines[engines.len() - 1];
            engine.call(id, time, scope).map_err(|error| self.wrap(id, &error))
        })
    }

    fn sample(&self, id: u32, time: f64) -> Vec<f64> {
        match self.entries.get(&id).map(|entry| &entry.raw) {
            Some(Raw::Numbers(track)) => track.sample(time),
            Some(Raw::Orientation(track)) => track.sample_orientation(time),
            _ => Vec::new(),
        }
    }

    fn sample_path(&self, id: u32, time: f64) -> Vec<Vec<f64>> {
        let Some(Raw::Path(track)) = self.entries.get(&id).map(|entry| &entry.raw) else {
            return Vec::new();
        };
        let path = track.sample(time);
        let flat = |points: &[[f64; 2]]| points.iter().flatten().copied().collect::<Vec<f64>>();
        vec![vec![f64::from(u8::from(path.closed))], flat(&path.v), flat(&path.i), flat(&path.o)]
    }

    fn key_times(&self, id: u32) -> Vec<f64> {
        match self.entries.get(&id).map(|entry| &entry.raw) {
            Some(Raw::Numbers(track)) | Some(Raw::Orientation(track)) => {
                track.keys().iter().map(|key| key.time).collect()
            }
            Some(Raw::Path(track)) => track.keys().iter().map(|key| key.time).collect(),
            _ => Vec::new(),
        }
    }
}

struct Engine {
    key: u64,
    entry: Option<Persistent<Function<'static>>>,
    checks_left: Rc<Cell<u32>>,
    context: Context,
    _runtime: Runtime,
}

fn message_of(error: CaughtError<'_>, checks_left: u32) -> String {
    if checks_left == 0 {
        return format!("it ran longer than {} steps", CHECKS_PER_VALUE * STEPS_PER_CHECK);
    }
    match error {
        CaughtError::Exception(exception) => {
            exception.message().filter(|message| !message.is_empty()).unwrap_or_else(|| "an error".to_owned())
        }
        CaughtError::Value(value) => Coerced::<String>::from_js(&value.ctx().clone(), value)
            .map_or_else(|_| "an error".to_owned(), |text| text.0),
        CaughtError::Error(error) => error.to_string(),
    }
}

impl Engine {
    fn start(program: &Arc<Program>) -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|error| error.to_string())?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let checks_left = Rc::new(Cell::new(u32::MAX));
        let (counter, meter) = (checks_left.clone(), checks_left.clone());
        runtime.set_interrupt_handler(Some(Box::new(move || {
            counter.set(counter.get().saturating_sub(1));
            counter.get() == 0
        })));
        let context = Context::full(&runtime).map_err(|error| error.to_string())?;
        let entry = context.with(|ctx| {
            let start = |ctx: &Ctx<'_>| -> rquickjs::Result<Persistent<Function<'static>>> {
                let prelude: Function = ctx.eval(PRELUDE)?;
                let (values, paths, keys) = (program.clone(), program.clone(), program.clone());
                let entry: Function = prelude.call((
                    program.json.as_str(),
                    Func::from(move |id: u32, time: f64| values.sample(id, time)),
                    Func::from(move |id: u32, time: f64| paths.sample_path(id, time)),
                    Func::from(move |id: u32| keys.key_times(id)),
                    Func::from(move |ctx: Ctx<'_>, size: f64| {
                        let checks = (size / f64::from(STEPS_PER_CHECK)).ceil() as u32;
                        meter.set(meter.get().saturating_sub(checks));
                        if meter.get() == 0 {
                            Err(Exception::throw_message(&ctx, "the work is too long"))
                        } else {
                            Ok(())
                        }
                    }),
                ))?;
                Ok(Persistent::save(ctx, entry))
            };
            start(&ctx).catch(&ctx).map_err(|error| message_of(error, 1))
        })?;
        Ok(Self { key: program.key, entry: Some(entry), checks_left, context, _runtime: runtime })
    }

    fn call<T>(&self, id: u32, time: f64, scope: Scope) -> Result<T, String>
    where
        T: for<'js> FromJs<'js>,
    {
        self.checks_left.set(CHECKS_PER_VALUE);
        let entry = self.entry.clone().ok_or("the engine has stopped")?;
        self.context.with(|ctx| {
            let call = |ctx: &Ctx<'_>| -> rquickjs::Result<T> {
                let entry = entry.restore(ctx)?;
                entry.call((id, time, scope.text_index, scope.text_total, scope.selector_value))
            };
            call(&ctx).catch(&ctx).map_err(|error| message_of(error, self.checks_left.get()))
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.context.with(|_| self.entry.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(source: &str, k: Value, more: Value) -> Arc<Program> {
        let mut root = json!({
            "w": 200, "h": 100, "fr": 10, "ip": 0, "op": 60, "nm": "Main",
            "markers": [{"cm": "beat", "tm": 20, "dr": 5}],
            "layers": [
                {"ty": 3, "nm": "Ball", "ind": 1, "ip": 0, "op": 60, "ks": {"r": {"a": 0, "k": k, "x": source}}},
                {"ty": 3, "nm": "Control", "ind": 2, "ip": 0, "op": 60,
                 "ks": {"p": {"a": 0, "k": [30, 40]}, "s": {"a": 0, "k": [50, 50]}},
                 "ef": [{"ty": 5, "nm": "Speed", "ef": [{"ty": 0, "nm": "Slider", "v": {"a": 0, "k": 7}}]}]}
            ]
        });
        root.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        Program::of(root.as_object_mut().unwrap()).unwrap().unwrap()
    }

    fn at(source: &str, time: f64) -> Result<Vec<f64>, String> {
        let program = program(source, json!(4), json!({}));
        let id = *program.entries.iter().find(|(_, entry)| entry.label.contains("Ball")).unwrap().0;
        program.vector(id, time)
    }

    fn keyed(source: &str, time: f64) -> f64 {
        let keys =
            json!([{"t": 0, "s": [0], "i": {"x": [1], "y": [1]}, "o": {"x": [0], "y": [0]}}, {"t": 10, "s": [100]}]);
        let program = program(source, keys, json!({}));
        program.vector(0, time).unwrap()[0]
    }

    #[test]
    fn exported_expressions_return_through_their_result_variable() {
        assert_eq!(at("var $bm_rt; $bm_rt = $bm_sum(value, time);", 15.0).unwrap(), [5.5]);
    }

    #[test]
    fn a_plain_expression_gives_its_last_value() {
        assert_eq!(at("gain = 3; value * gain", 0.0).unwrap(), [12.0]);
        assert_eq!(at("if (time > 1) { 8 } else { 2 }", 20.0).unwrap(), [8.0]);
        assert_eq!(at("value + 1;", 0.0).unwrap(), [5.0]);
        assert_eq!(at("{ a: 7 }", 0.0).unwrap(), [7.0]);
        assert_eq!(at("time = 10; time", 0.0).unwrap(), [10.0]);
        assert_eq!(at("posterizeTime(2); time", 7.0).unwrap(), [0.5]);
    }

    #[test]
    fn a_value_left_behind_is_not_seen_by_the_next_expression() {
        let program = program("typeof left === 'undefined' ? (left = 1, 5) : 9", json!(0), json!({}));
        assert_eq!(program.vector(0, 0.0).unwrap(), [5.0]);
        assert_eq!(program.vector(0, 1.0).unwrap(), [5.0]);
    }

    #[test]
    fn other_layers_and_their_controls_can_be_read() {
        assert_eq!(at("thisComp.layer('Control').effect('Speed')('Slider') * 2", 0.0).unwrap(), [14.0]);
        assert_eq!(at("thisComp.layer(2).transform.position[1]", 0.0).unwrap(), [40.0]);
        assert_eq!(at("thisComp.layer('Control').toComp([10, 10])[0]", 0.0).unwrap(), [35.0]);
        assert_eq!(at("thisComp.width + index", 0.0).unwrap(), [201.0]);
        assert_eq!(at("thisComp.marker.key('beat').time", 0.0).unwrap(), [2.0]);
    }

    #[test]
    fn loops_repeat_the_keyframes() {
        for (source, time, expected) in [
            ("loopOut()", 25.0, 50.0),
            ("loopOut('pingpong')", 13.0, 70.0),
            ("loopOut('offset')", 25.0, 250.0),
            ("loopOut('continue')", 12.0, 120.0),
            ("loopIn('cycle')", -3.0, 70.0),
            ("loopOutDuration('cycle', 0.5)", 12.0, 70.0),
        ] {
            let actual = keyed(source, time);
            assert!((actual - expected).abs() < 1.0e-6, "{source} gives {actual}, not {expected}");
        }
    }

    #[test]
    fn interpolation_follows_after_effects() {
        assert_eq!(at("linear(time, 0, 2, 10, 20)", 10.0).unwrap(), [15.0]);
        assert_eq!(at("ease(time, 0, 2, 10, 20)", 30.0).unwrap(), [20.0]);
        assert!((at("ease(1, 0, 2, 0, 1)", 0.0).unwrap()[0] - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_wiggle_is_the_same_on_every_thread_and_differs_over_time() {
        let shaken = |time: f64| at("wiggle(3, 20)", time).unwrap()[0];
        let elsewhere = std::thread::spawn(move || at("wiggle(3, 20)", 7.0).unwrap()[0]).join().unwrap();
        assert_eq!(shaken(7.0), elsewhere);
        assert_ne!(shaken(7.0), shaken(8.0));
        assert!((shaken(7.0) - 4.0).abs() <= 20.0);
        assert_eq!(at("seedRandom(3, true); random()", 1.0), at("seedRandom(3, true); random()", 9.0));
        assert_ne!(at("random()", 1.0), at("random()", 9.0));
    }

    #[test]
    fn a_failure_names_the_layer_and_the_property() {
        let error = at("missing + 1", 0.0).unwrap_err();
        assert!(error.contains("\"Ball\"") && error.contains("rotation") && error.contains("missing"), "{error}");
        assert!(at("0 / 0", 0.0).unwrap_err().contains("not a number"));
        assert!(at("thisComp.layer('Nobody').index", 0.0).unwrap_err().contains("Nobody"));
        assert!(at("(", 0.0).is_err());
    }

    #[test]
    fn an_endless_expression_is_stopped() {
        assert!(at("while (true) {}", 0.0).unwrap_err().contains("steps"));
        assert!(at("try { while (true) {} } catch (e) { 1 }", 0.0).unwrap_err().contains("steps"));
    }

    #[test]
    fn long_work_inside_one_call_is_stopped() {
        for source in [
            "var a = []; a.length = 4294967295; a.join('').length",
            "var a = []; a.length = 4294967295; a.reverse().length",
            "var a = []; a.length = 4294967295; a.sort().length",
            "Array.prototype.lastIndexOf.call({ length: 9007199254740991 }, 1)",
            "var s = 'a'.repeat(5e7); s.indexOf('a'.repeat(2e7) + 'b')",
            "var s = 'a'.repeat(5e7); while (true) s.indexOf('b')",
        ] {
            let error = at(source, 0.0).unwrap_err();
            assert!(error.contains("steps"), "{source}: {error}");
        }
    }

    #[test]
    fn nothing_an_expression_leaves_behind_changes_a_later_frame() {
        for source in [
            "Reflect.n = (Reflect.n || 0) + 1; Reflect.n || 0",
            "isNaN.n = (isNaN.n || 0) + 1; isNaN.n || 0",
            "var p = Object.getPrototypeOf(Uint8Array.prototype); p.n = (p.n || 0) + 1; p.n || 0",
            "var p = Object.getPrototypeOf([][Symbol.iterator]()); p.n = (p.n || 0) + 1; p.n || 0",
            "var p = (function* () {}).constructor; p.n = (p.n || 0) + 1; p.n || 0",
            "var p = $bm_sum.constructor.prototype; p.n = (p.n || 0) + 1; p.n || 0",
            "var c = arguments.callee; c.n = (c.n || 0) + 1; c.n || 0; $bm_rt = c.n || 0",
            "var before = parseInt('3'); parseInt = function () { return 9; }; before",
            "Reflect = 5; Object = 6; [3].map(function (n) { return n; })[0]",
            "var before = typeof Reflect === 'object' ? 1 : 0; delete globalThis.Reflect; before",
            "var layer = thisComp.layer('Control'); layer.transform.position.value[0] += 1; layer.transform.position[0]",
        ] {
            let warm = program(source, json!(4), json!({}));
            let first = warm.vector(0, 0.0);
            assert_eq!(first, warm.vector(0, 1.0), "{source}");
            assert_eq!(first, program(source, json!(4), json!({})).vector(0, 1.0), "{source}");
        }
    }

    #[test]
    fn a_changed_copy_of_another_value_does_not_change_that_layer() {
        let more = json!({"layers": [
            {"ty": 3, "nm": "Reader", "ind": 1, "ip": 0, "op": 60, "ks": {"p": {"a": 0, "k": [0, 0],
                "x": "var v = thisComp.layer('Source').transform.position.value; v[0] += 10; v"}}},
            {"ty": 3, "nm": "Source", "ind": 2, "ip": 0, "op": 60, "ks": {"p": {"a": 0, "k": [1, 2], "x": "[time, 5]"}}}
        ]});
        let program = program("0", json!(0), more);
        assert_eq!(program.vector(0, 20.0).unwrap(), [12.0, 5.0]);
        assert_eq!(program.vector(1, 20.0).unwrap(), [2.0, 5.0]);
    }

    #[test]
    fn layers_that_read_each_other_give_the_same_value_from_any_start_frame() {
        let read = |other: &str| format!("thisComp.layer('{other}').transform.rotation.valueAtTime(time - 0.1) + 1");
        let turned = |name: &str, other: &str| json!({"ty": 3, "nm": name, "ip": 0, "op": 60, "ks": {"r": {"a": 0, "k": 0, "x": read(other)}}});
        let more = json!({"layers": [turned("A", "B"), turned("B", "A")]});
        let warm = program("0", json!(0), more.clone());
        for frame in 0..8 {
            for id in [0, 1] {
                let cold = program("0", json!(0), more.clone()).vector(id, f64::from(frame)).unwrap();
                assert_eq!(warm.vector(id, f64::from(frame)).unwrap(), cold, "value {id} at frame {frame}");
            }
        }
    }

    #[test]
    fn the_clock_and_unseeded_chance_are_out_of_reach() {
        for name in ["Date", "performance", "Atomics", "SharedArrayBuffer"] {
            assert_eq!(at(&format!("typeof {name} === 'undefined' ? 1 : 0"), 0.0).unwrap(), [1.0], "{name}");
        }
        assert!(at("Date.now()", 0.0).unwrap_err().contains("Date"));
        assert!(at("new Function('return typeof Date')() === 'undefined' ? 1 : 0", 0.0).unwrap() == [1.0]);
        assert!(at("Math.random()", 0.0).unwrap_err().contains("random()"));
    }
}
