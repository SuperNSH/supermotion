use serde_json::{Map, Value};

pub(super) type Object = Map<String, Value>;

pub(super) fn rec_of<'a>(value: &'a Value, where_: &str) -> Result<&'a Object, String> {
    value.as_object().ok_or_else(|| format!("Lottie: {where_} must be an object, got {}", describe(value)))
}

pub(super) fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Array(_) => "an array".to_owned(),
        Value::Object(_) => "an object".to_owned(),
        Value::String(text) => format!("{text:?}"),
        other => other.to_string(),
    }
}

pub(super) fn numbers_of(value: &Value, where_: &str) -> Result<Vec<f64>, String> {
    let one = std::slice::from_ref(value);
    let list = value.as_array().map_or(one, Vec::as_slice);
    let out = list
        .iter()
        .map(|entry| {
            entry
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("Lottie: {where_} must hold finite numbers, got {}", describe(entry)))
        })
        .collect::<Result<Vec<f64>, String>>()?;
    if out.is_empty() {
        return Err(format!("Lottie: {where_} must hold at least one number"));
    }
    Ok(out)
}

pub(super) fn number_of(value: Option<&Value>, where_: &str, fallback: f64) -> Result<f64, String> {
    match value {
        None | Some(Value::Null) => Ok(fallback),
        Some(value) => Ok(numbers_of(value, where_)?[0]),
    }
}

pub(super) fn positive_of(value: Option<&Value>, key: &str) -> Result<f64, String> {
    let number = number_of(value, key, f64::NAN)?;
    if number > 0.0 {
        return Ok(number);
    }
    Err(format!(
        "Lottie: {key} must be a positive number, got {}",
        value.map_or_else(|| "undefined".to_owned(), describe)
    ))
}

pub(super) fn text_or_number(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(super) fn is_set(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64() == Some(1.0),
        _ => false,
    }
}

pub(super) fn integer_of(value: Option<&Value>, where_: &str, fallback: i64) -> Result<i64, String> {
    let number = number_of(value, where_, fallback as f64)?;
    if number.fract() != 0.0 || number.abs() > 1.0e9 {
        return Err(format!("Lottie: {where_} must be a whole number, got {number}"));
    }
    Ok(number as i64)
}

pub(super) fn name_of(object: &Object, fallback: &str) -> String {
    object
        .get("nm")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .or_else(|| object.get("mn").and_then(Value::as_str))
        .unwrap_or(fallback)
        .to_owned()
}
