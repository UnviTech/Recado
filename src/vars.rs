//! Variables {{asi}} y entornos de http-client.env.json (formato de Rider).
//!
//! EMPIEZA A LEER POR AQUÍ: es el archivo más sencillo.
//!
//! Vocabulario mínimo viniendo de C#:
//!   &str / String      texto prestado (solo lectura) / texto propio (se puede ampliar)
//!   &T / &mut T        presto un dato para leerlo / para modificarlo
//!   Vec<T>             List<T>
//!   Option<T>          T?  -> vale Some(x) o None
//!   Result<T, E>       el resultado o el error, en lugar de lanzar una excepción
//!   ? al final         "si es None o Err, sal ya de la función devolviéndolo"
//!   |x| ...            x => ...   (lambda)
//!   última línea sin ; es el valor que devuelve la función (no hace falta return)
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Un alias, como `using Vars = SortedDictionary<string, string>`.
pub type Vars = BTreeMap<String, String>;

/// Los entornos: nombre ("dev", "prod") -> sus variables.
/// Es una struct con un único campo sin nombre, al que se accede con `.0`.
/// `derive(Default)` genera el constructor vacío: `Envs::default()`.
#[derive(Default)]
pub struct Envs(pub BTreeMap<String, Vars>);

/// Un valor JSON como texto. Las cadenas van sin comillas; un número o un
/// objeto, tal como se escriben en JSON.
/// `match` es el `switch` de C#, pero obliga a cubrir todos los casos.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

impl Envs {
    /// Los archivos privados se leen al final y tienen prioridad.
    /// Devuelve una tupla: los entornos y los errores encontrados. Un archivo
    /// mal escrito no impide leer los demás.
    pub fn load(files: &[PathBuf]) -> (Self, Vec<String>) {
        let (mut out, mut errors) = (Envs::default(), vec![]);
        let mut sorted: Vec<_> = files.iter().collect();
        // false va antes que true: los que contienen ".private." quedan al final.
        sorted.sort_by_key(|p| p.to_string_lossy().contains(".private."));
        for p in sorted {
            // Encadena dos pasos que pueden fallar: leer el archivo y entender el JSON.
            // `map_err` convierte cada error en texto; `and_then` solo sigue si fue bien.
            // '\u{feff}' es el BOM que algunos editores de Windows ponen al principio.
            let parsed = std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|t| {
                serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
            });
            match parsed {
                Ok(Value::Object(envs)) => {
                    for (name, vals) in envs {
                        // Busca el entorno o lo crea vacío, y añade sus variables. Si una ya
                        // existía, `extend` la reemplaza: por eso manda el archivo privado.
                        let e = out.0.entry(name).or_default();
                        if let Value::Object(m) = vals {
                            e.extend(m.iter().map(|(k, v)| (k.clone(), value_text(v))));
                        }
                    }
                }
                Ok(_) => errors.push(format!("{}: se esperaba un objeto JSON", p.display())),
                Err(e) => errors.push(format!("{}: {e}", p.display())),
            }
        }
        (out, errors)
    }
}

/// 16 bytes al azar. /dev/urandom es de Linux: habría que cambiarlo en Windows.
fn random() -> [u8; 16] {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b
}

/// Variables que se calculan en el momento, como en Rider: {{$uuid}}, {{$timestamp}}...
fn dynamic(name: &str) -> Option<String> {
    match name {
        "$uuid" | "$guid" | "$random.uuid" => {
            let mut b = random();
            // Estos dos bytes marcan que es un UUID versión 4 (aleatorio).
            b[6] = b[6] & 0x0f | 0x40;
            b[8] = b[8] & 0x3f | 0x80;
            let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
            Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
        }
        "$timestamp" => Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs().to_string()),
        "$randomInt" => Some((u16::from_le_bytes([random()[0], random()[1]]) % 1000).to_string()),
        _ => None,
    }
}

/// Sustituye las variables; devuelve también las que no existen.
pub fn resolve(text: &str, vars: &Vars) -> (String, Vec<String>) {
    let mut missing = vec![];
    let out = expand(text, vars, 0, &mut missing);
    (out, missing)
}

/// Recorre el texto buscando {{...}}. Se llama a sí misma porque el valor de una
/// variable puede contener otras. `depth` corta los bucles (a = {{b}}, b = {{a}}).
/// `missing` es `&mut`: la función va apuntando ahí las que no encuentra.
fn expand(text: &str, vars: &Vars, depth: u8, missing: &mut Vec<String>) -> String {
    let (mut out, mut rest) = (String::new(), text);
    // `while let`: repite mientras `find` devuelva algo. `a` es la posición.
    while let Some(a) = rest.find("{{") {
        // `let ... else`: si no hay cierre }}, sale del bucle.
        let Some(len) = rest[a..].find("}}") else { break };
        out.push_str(&rest[..a]);
        let name = rest[a + 2..a + len].trim();
        match vars.get(name) {
            Some(v) if depth < 8 => out.push_str(&expand(v, vars, depth + 1, missing)),
            _ => match dynamic(name) {
                Some(v) => out.push_str(&v),
                // No existe: se apunta una sola vez y se deja el {{texto}} como estaba.
                None => {
                    if !missing.iter().any(|m| m == name) {
                        missing.push(name.into());
                    }
                    out.push_str(&rest[a..a + len + 2]);
                }
            },
        }
        rest = &rest[a + len + 2..];
    }
    out.push_str(rest);
    out
}

/// `data.items[0].id`, `$.token` o `token`.
/// Baja por el JSON paso a paso. Devuelve None si algún tramo no existe.
pub fn json_path(v: &Value, path: &str) -> Option<String> {
    // "$.items[0].id" se convierte en ".items.0.id" y luego se parte por puntos.
    let p = path.trim().trim_start_matches('$').replace('[', ".").replace(']', "");
    let mut cur = v;
    for k in p.split('.').filter(|k| !k.is_empty()) {
        cur = match cur {
            Value::Array(a) => a.get(k.parse::<usize>().ok()?)?,
            // Primero el nombre exacto; si no está, sin distinguir mayúsculas.
            Value::Object(o) => o.get(k).or_else(|| o.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|x| x.1))?,
            _ => return None,
        };
    }
    // `cond.then(|| x)` equivale a `cond ? x : null`.
    (!cur.is_null()).then(|| value_text(cur))
}

/// URL de la API según launchSettings.json, si el proyecto la tiene.
pub fn launch_url(root: &Path) -> Option<String> {
    let mut found: Vec<PathBuf> = crate::walk(root, &|p| p.ends_with("Properties/launchSettings.json"));
    // Primero los proyectos con "api" en la ruta (Unova.API antes que Unova.Web).
    found.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains("api"));
    for p in found {
        let Ok(t) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) else { continue };
        // Esto es LINQ con otros nombres: flat_map = SelectMany, filter_map =
        // Select + Where, collect = ToList. "applicationUrl" trae varias separadas por ;
        let urls: Vec<String> = v["profiles"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values())
            .filter_map(|p| p["applicationUrl"].as_str())
            .flat_map(|s| s.split(';').map(|u| u.trim().trim_end_matches('/').to_string()))
            .collect();
        if let Some(u) = urls.iter().find(|u| u.starts_with("https")).or(urls.first()) {
            return Some(u.clone());
        }
    }
    None
}

// Los tests viven en el mismo archivo y solo se compilan con `cargo test`.
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves() {
        let v: Vars = [("a".into(), "{{b}}/x".into()), ("b".into(), "http://h".into()), ("l".into(), "{{l}}".into())].into();
        assert_eq!(resolve("{{ a }}/{{no}}", &v), ("http://h/x/{{no}}".into(), vec!["no".into()]));
        assert_eq!(resolve("{{l}}", &v).1, vec!["l".to_string()]);
        assert_eq!(resolve("{{$uuid}}", &v).0.len(), 36);
    }
    #[test]
    fn paths() {
        let v = serde_json::json!({"Data":{"items":[{"id":7}]},"n":null});
        assert_eq!(json_path(&v, "$.data.items[0].id"), Some("7".into()));
        assert_eq!(json_path(&v, "n"), None);
    }
}
