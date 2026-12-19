use serde_json::Value;
use std::sync::LazyLock;

static CATALOG: LazyLock<(&str, Value)> = LazyLock::new(|| {
    let (language, strings) = sys_locale::get_locales()
        .find_map(|s| match s.split(['-', '_']).next()? {
            "cs" => Some(("cs", include_str!("locales/cs.json"))),
            "ru" => Some(("ru", include_str!("locales/ru.json"))),
            "sk" => Some(("sk", include_str!("locales/sk.json"))),
            "en" => Some(("en", include_str!("locales/en.json"))),
            _ => None,
        })
        .unwrap_or(("en", include_str!("locales/en.json")));
    (language, serde_json::from_str(strings).unwrap())
});

pub fn tr(key: &str) -> &'static str {
    let value = key.split('.').fold(&CATALOG.1, |v, k| &v[k]);
    value
        .as_str()
        .unwrap_or_else(|| panic!("missing translation {key}"))
}

pub fn plural(key: &str, n: usize) -> String {
    let category = match CATALOG.0 {
        "ru" if n % 10 == 1 && n % 100 != 11 => "one",
        "ru" if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => "few",
        "ru" => "many",
        "cs" | "sk" if (2..=4).contains(&n) => "few",
        _ if n == 1 => "one",
        _ => "other",
    };
    let v = &CATALOG.1[key];
    v[category]
        .as_str()
        .unwrap_or_else(|| v["other"].as_str().unwrap())
        .replace("{count}", &n.to_string())
}
