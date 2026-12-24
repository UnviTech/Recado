//! Importar y exportar comandos curl.
//!
//! No ejecuta curl: solo traduce entre su texto y nuestras peticiones.
use crate::client::{is_local, Outgoing};
use crate::http_file::{Header, Req};

/// Parte el comando en argumentos como lo haría la terminal: respeta comillas
/// simples, dobles y la \ de final de línea. Lee letra a letra.
/// `cur` es el argumento que se está formando; `any` indica que hubo comillas,
/// para no perder un argumento vacío ('').
fn split(s: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut any) = (vec![], String::new(), false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                any = true;
                loop {
                    match it.next() {
                        Some('\'') => break,
                        Some(x) => cur.push(x),
                        None => return Err("Falta cerrar una comilla simple.".into()),
                    }
                }
            }
            '"' => {
                any = true;
                loop {
                    match it.next() {
                        Some('"') => break,
                        Some('\\') => match it.next() {
                            // `x @ (...)`: si es una de estas letras, guárdala en x.
                            Some(x @ ('"' | '\\' | '$' | '`')) => cur.push(x),
                            Some('\n') => {}
                            Some(x) => cur.extend(['\\', x]),
                            None => {}
                        },
                        Some(x) => cur.push(x),
                        None => return Err("Falta cerrar una comilla doble.".into()),
                    }
                }
            }
            '\\' => match it.next() {
                Some('\r') => { it.next_if_eq(&'\n'); }
                Some('\n') | None => {}
                Some(x) => { any = true; cur.push(x) }
            },
            c if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    // `take` se lleva el contenido y deja `cur` vacío, sin copiar.
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// Codifica en base64, para `-u usuario:clave`. Agrupa de 3 en 3 bytes (24 bits) y
/// los reparte en 4 letras de 6 bits. No hace falta entenderla para mantener la app.
fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3).map(|c| {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        (0..4).map(|i| if i > c.len() { '=' } else { T[(n >> (18 - 6 * i) & 63) as usize] as char }).collect::<String>()
    }).collect()
}

/// Convierte un comando curl en una petición.
/// Para admitir una opción nueva, añade un caso al `match` de más abajo.
pub fn import(cmd: &str) -> Result<Req, String> {
    let args = split(cmd.trim())?;
    if args.first().map(String::as_str) != Some("curl") {
        return Err("El texto debe empezar por «curl».".into());
    }
    let mut r = Req::default();
    let (mut method, mut data, mut get) = (None, Vec::<String>::new(), false);
    let mut it = args.into_iter().skip(1);
    while let Some(a) = it.next() {
        // -XPOST y --request=POST también valen.
        let (flag, inline) = if let Some((f, v)) = a.strip_prefix("--").and_then(|x| x.split_once('=')) {
            (format!("--{f}"), Some(v.to_string()))
        } else if a.len() > 2 && a.is_char_boundary(2) && ["-X", "-H", "-d", "-u", "-A", "-b"].contains(&&a[..2]) {
            (a[..2].to_string(), Some(a[2..].to_string()))
        } else {
            (a.clone(), None)
        };
        // Dos lambdas de ayuda. `val` da el valor de la opción: el pegado (-XPOST) o,
        // si no lo hay, el argumento siguiente. `head` añade una cabecera.
        let mut val = || inline.clone().or_else(|| it.next()).ok_or(format!("Falta el valor de {flag}."));
        let mut head = |n: &str, v: String| r.headers.push(Header { on: true, name: n.into(), value: v });
        match flag.as_str() {
            "-X" | "--request" => method = Some(val()?.to_uppercase()),
            "-H" | "--header" => {
                let h = val()?;
                if let Some((k, v)) = h.split_once(':') {
                    head(k.trim(), v.trim().into());
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => data.push(val()?),
            "--json" => {
                data.push(val()?);
                head("Content-Type", "application/json".into());
                head("Accept", "application/json".into());
            }
            "-u" | "--user" => head("Authorization", format!("Basic {}", base64(val()?.as_bytes()))),
            "-A" | "--user-agent" => head("User-Agent", val()?),
            "-b" | "--cookie" => head("Cookie", val()?),
            "--url" => r.url = val()?,
            "-G" | "--get" => get = true,
            "-I" | "--head" => method = Some("HEAD".into()),
            // Opciones que aquí no pintan nada: se lee su valor y se ignora.
            "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "-w" | "--write-out" | "--cacert" => { val()?; }
            "-F" | "--form" | "-T" | "--upload-file" | "--data-urlencode" => return Err(format!("Todavía no se puede importar {flag}.")),
            // Cualquier otra opción se ignora; lo que no empieza por - es la URL.
            f if f.starts_with('-') => {}
            _ => r.url = a,
        }
    }
    if r.url.is_empty() {
        return Err("No encuentro la URL en el comando.".into());
    }
    // Igual que curl: varios -d se unen con &, y con -G van en la dirección.
    let joined = data.join("&");
    if get && !joined.is_empty() {
        r.url = format!("{}{}{joined}", r.url, if r.url.contains('?') { '&' } else { '?' });
    } else if !data.is_empty() {
        if !r.headers.iter().any(|h| h.name.eq_ignore_ascii_case("content-type")) {
            r.headers.push(Header { on: true, name: "Content-Type".into(), value: "application/x-www-form-urlencoded".into() });
        }
        r.body = joined;
    }
    r.method = method.unwrap_or(if data.is_empty() || get { "GET" } else { "POST" }.into());
    r.name = "Importada de curl".into();
    Ok(r)
}

/// Encierra el texto entre comillas simples de forma segura para la terminal.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Convierte una petición en un comando curl. Añade -k (no validar el
/// certificado) solo en localhost, igual que hace la app al enviar.
pub fn export(o: &Outgoing) -> String {
    let mut s = format!("curl -X {} {}", o.method, quote(&o.url));
    if o.url.starts_with("https") && is_local(&o.url) {
        s.push_str(" -k");
    }
    for (k, v) in &o.headers {
        s.push_str(&format!(" \\\n  -H {}", quote(&format!("{k}: {v}"))));
    }
    if !o.body.is_empty() {
        s.push_str(&format!(" \\\n  --data-raw {}", quote(&String::from_utf8_lossy(&o.body))));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports() {
        let r = import("curl -XPOST https://h/a \\\n -H 'A: b' -H \"C: d\" --data-raw '{\"x\":\"it'\\''s\"}'").unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str(), r.body.as_str()), ("POST", "https://h/a", "{\"x\":\"it's\"}"));
        assert_eq!(import("curl h -u user:pass").unwrap().headers[0].value, "Basic dXNlcjpwYXNz");
        assert_eq!(import("curl -G h -d a=1 -d b=2").unwrap().url, "h?a=1&b=2");
        assert!(import("wget h").is_err() && import("curl 'h").is_err() && import("curl -X").is_err());
    }
    #[test]
    fn round_trip() {
        let o = Outgoing { method: "PUT".into(), url: "https://h/a?b=1".into(), headers: vec![("X".into(), "it's".into())], body: b"a'b".to_vec() };
        let r = import(&export(&o)).unwrap();
        assert_eq!((r.method, r.url, r.body.as_bytes(), r.headers[0].value.as_str()), (o.method, o.url, &o.body[..], "it's"));
    }
}
