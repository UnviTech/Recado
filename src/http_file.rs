//! Lectura y escritura de archivos .http. Solo se reescriben las peticiones
//! editadas: el resto del archivo se conserva byte a byte.
//!
//! ES EL ARCHIVO MÁS DELICADO: un fallo aquí puede estropear tus .http.
//! Si lo cambias, ejecuta `cargo test` antes de usarlo con archivos de verdad.
//!
//! El recorrido es:
//!   texto del archivo -> from_text -> bloques -> parse_req -> Req (lo que edita la ventana)
//!   Req -> render -> texto del bloque -> to_text -> save
//!
//! Un bloque es lo que hay entre un ### y el siguiente. Cada uno guarda su texto
//! original (`raw`); si no se ha tocado, se escribe ese texto tal cual.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Los métodos del desplegable. `[&str; 7]` es un array de tamaño fijo: si añades
/// uno, cambia también el 7.
pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Una cabecera. `on` es la casilla: desactivada se guarda como comentario.
/// `derive(PartialEq)` permite compararlas con ==, por valor, como en un record.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub on: bool,
    pub name: String,
    pub value: String,
}

/// Una petición tal como se edita en la ventana, con sus {{variables}} sin sustituir.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Req {
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<Header>,
    pub body: String,
    /// `# @capture variable = ruta.en.el.json`
    pub captures: Vec<(String, String)>,
    /// Comentarios y variables previos a la petición.
    pub notes: Vec<String>,
    /// Scripts de respuesta de Rider (`> {% ... %}`): se conservan sin ejecutar.
    pub tail: String,
}

impl Req {
    /// ¿Se le puede añadir el token? No, si ya tiene Authorization (aunque esté
    /// desactivada: alguien lo decidió así) o si es la que lo captura: el login se
    /// envía cuando {{token}} aún no tiene valor, y fallaría.
    pub fn wants_token(&self) -> bool {
        !self.headers.iter().any(|h| h.name.trim().eq_ignore_ascii_case("authorization"))
            && !self.captures.iter().any(|c| c.0.trim() == "token")
    }

    /// Añade la cabecera con la variable, nunca con el valor: así el token no
    /// acaba escrito en el archivo.
    pub fn add_token(&mut self) {
        self.headers.push(Header { on: true, name: "Authorization".into(), value: "Bearer {{token}}".into() });
    }
}

/// Un trozo del archivo. `req` es None si no contiene ninguna petición (por
/// ejemplo, el principio del archivo cuando solo tiene variables).
/// Los campos sin `pub` son privados de este archivo.
pub struct Block {
    pub id: u64,
    has_sep: bool,
    raw: String,
    pub req: Option<Req>,
    pub dirty: bool,
}

/// Un archivo .http abierto. `disk` es el texto que había en disco al leerlo: si al
/// guardar ya no coincide, es que otro programa lo ha cambiado.
/// `removed` indica que se ha eliminado alguna petición.
pub struct HttpFile {
    pub path: PathBuf,
    pub blocks: Vec<Block>,
    pub disk: String,
    pub removed: bool,
}

/// Un número distinto para cada bloque. Es un contador estático seguro entre
/// hilos, como Interlocked.Increment.
fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Si la línea es un comentario (# o //), devuelve su texto. Si no, None.
/// El resultado es un trozo de `line`, no una copia: por eso es &str.
fn comment(line: &str) -> Option<&str> {
    let t = line.trim_start();
    t.strip_prefix("//").or_else(|| t.strip_prefix('#')).map(str::trim)
}

/// ¿Es un nombre de cabecera válido según el estándar HTTP?
fn is_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

impl Block {
    fn parse(raw: String, has_sep: bool) -> Self {
        let req = parse_req(&raw, has_sep);
        Block { id: next_id(), has_sep, raw, req, dirty: false }
    }
}

/// Lee una petición por partes y en orden: nombre, comentarios, método y dirección,
/// cabeceras, cuerpo y scripts. `lines` es un cursor que avanza de línea en línea.
fn parse_req(raw: &str, has_sep: bool) -> Option<Req> {
    let mut r = Req::default();
    // `peekable` permite mirar la línea siguiente sin gastarla.
    let mut lines = raw.lines().peekable();
    if has_sep {
        r.name = lines.next()?.trim_start_matches('#').trim().to_string();
    }
    // Hasta la línea de petición: comentarios, variables y huecos.
    // `loop` puede devolver un valor: el que acompaña a `break`.
    let first = loop {
        let line = lines.next()?;
        let t = line.trim();
        if let Some(c) = comment(line) {
            if let Some((k, v)) = c.strip_prefix("@capture ").and_then(|x| x.split_once('=')) {
                r.captures.push((k.trim().into(), v.trim().into()));
                continue;
            }
            if let Some(n) = c.strip_prefix("@name") {
                if r.name.is_empty() {
                    r.name = n.trim_start_matches([' ', '=']).trim().into();
                }
            }
            r.notes.push(line.into());
        } else if t.starts_with('@') {
            r.notes.push(line.into());
        } else if !t.is_empty() {
            break t.to_string();
        }
    };
    // "POST https://..." trae método. Si solo hay una dirección, es un GET.
    let (method, url) = match first.split_once(char::is_whitespace) {
        Some((m, u)) if m.chars().all(|c| c.is_ascii_uppercase()) => (m.to_string(), u.trim().to_string()),
        _ => ("GET".to_string(), first),
    };
    r.method = method;
    r.url = url;
    if let Some(i) = r.url.rfind(" HTTP/") {
        r.url.truncate(i);
    }
    // La dirección puede seguir en líneas sangradas que empiecen por ? & o /
    while let Some(l) = lines.peek() {
        let t = l.trim();
        if l.starts_with(char::is_whitespace) && (t.starts_with('?') || t.starts_with('&') || t.starts_with('/')) {
            r.url.push_str(t);
            lines.next();
        } else {
            break;
        }
    }
    // Cabeceras, hasta la primera línea vacía.
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let (on, text) = match comment(line) {
            Some(c) => (false, c),
            None => (true, line.trim()),
        };
        match text.split_once(':') {
            Some((k, v)) if is_token(k.trim()) => {
                r.headers.push(Header { on, name: k.trim().into(), value: v.trim().into() })
            }
            _ => r.notes.push(if on { format!("# {line}") } else { line.to_string() }),
        }
    }
    // Lo que queda es el cuerpo, hasta donde empiecen los scripts de Rider.
    let rest: Vec<&str> = lines.collect();
    let cut = rest.iter().position(|l| l.starts_with("> ") || l.starts_with(">>") || l.starts_with("<> ")).unwrap_or(rest.len());
    r.body = rest[..cut].join("\n").trim_end().to_string();
    r.tail = rest[cut..].join("\n").trim_end().to_string();
    Some(r)
}

/// Lo contrario de parse_req: convierte la petición en texto. Solo se usa con
/// las que se han editado.
fn render(r: &Req, has_sep: bool) -> String {
    let mut o = String::new();
    if has_sep {
        o.push_str(format!("### {}", r.name).trim_end());
        o.push('\n');
    }
    // El nombre va en el ### y, si el bloque no lo tiene, en un "# @name".
    let mut named = has_sep || r.name.is_empty();
    for n in &r.notes {
        if comment(n).is_some_and(|c| c.starts_with("@name")) {
            if !r.name.is_empty() && !named {
                o.push_str(&format!("# @name {}\n", r.name));
                named = true;
            }
            continue;
        }
        o.push_str(n);
        o.push('\n');
    }
    if !named {
        o.push_str(&format!("# @name {}\n", r.name));
    }
    for (k, v) in r.captures.iter().filter(|c| !c.0.trim().is_empty()) {
        o.push_str(&format!("# @capture {} = {}\n", k.trim(), v.trim()));
    }
    o.push_str(&format!("{} {}\n", r.method, r.url.trim().replace('\n', "")));
    for h in r.headers.iter().filter(|h| !h.name.trim().is_empty()) {
        o.push_str(&format!("{}{}: {}\n", if h.on { "" } else { "# " }, h.name.trim(), h.value.trim()));
    }
    if !r.body.trim().is_empty() {
        o.push_str(&format!("\n{}\n", r.body.trim_end()));
    }
    if !r.tail.is_empty() {
        o.push_str(&format!("\n{}\n", r.tail));
    }
    o.push('\n');
    o
}

impl HttpFile {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let disk = std::fs::read_to_string(path)?;
        Ok(Self::from_text(path, disk))
    }

    /// Divide el archivo en bloques. Trabaja con saltos \n y recuerda en `disk` si el
    /// original usaba los de Windows, para devolverlos al guardar.
    pub fn from_text(path: &Path, disk: String) -> Self {
        let text = disk.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let mut blocks = Vec::new();
        let (mut cur, mut sep) = (String::new(), false);
        for line in text.split_inclusive('\n') {
            if line.starts_with("###") {
                if !cur.is_empty() {
                    blocks.push(Block::parse(std::mem::take(&mut cur), sep));
                }
                sep = true;
            }
            cur.push_str(line);
        }
        if !cur.is_empty() {
            blocks.push(Block::parse(cur, sep));
        }
        HttpFile { path: path.into(), blocks, disk, removed: false }
    }

    /// ¿Hay algo sin guardar? Sin `return` ni `;`: la expresión es el resultado.
    pub fn dirty(&self) -> bool {
        self.removed || self.blocks.iter().any(|b| b.dirty)
    }

    /// El archivo completo, listo para guardar.
    pub fn to_text(&self) -> String {
        let mut o = String::new();
        for b in &self.blocks {
            if !o.is_empty() && !o.ends_with('\n') {
                o.push('\n');
            }
            if b.raw.is_empty() && !o.is_empty() && !o.ends_with("\n\n") {
                o.push('\n');
            }
            match &b.req {
                // La clave de todo: editado se vuelve a escribir; sin tocar, texto original.
                Some(r) if b.dirty => o.push_str(&render(r, b.has_sep)),
                _ => o.push_str(&b.raw),
            }
        }
        if self.disk.contains("\r\n") {
            o = o.replace('\n', "\r\n");
        }
        if self.disk.starts_with('\u{feff}') {
            o.insert(0, '\u{feff}');
        }
        o
    }

    /// Guarda sin dejar el archivo a medias si algo falla.
    /// Escribe en un archivo temporal y luego le cambia el nombre, que es una operación
    /// de todo o nada. `&mut self` porque el método modifica el propio objeto.
    pub fn save(&mut self) -> std::io::Result<()> {
        let text = self.to_text();
        let real = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let tmp = real.with_extension("http.tmp");
        std::fs::write(&tmp, &text)?;
        if let Ok(m) = std::fs::metadata(&real) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        std::fs::rename(&tmp, &real)?;
        // Se vuelve a leer lo guardado, conservando los identificadores para que la
        // ventana no pierda la petición seleccionada ni su respuesta.
        let ids: Vec<u64> = self.blocks.iter().map(|b| b.id).collect();
        *self = Self::from_text(&self.path.clone(), text);
        self.keep_ids(&ids);
        Ok(())
    }

    /// Pone a los bloques los identificadores dados, si hay los mismos.
    pub fn keep_ids(&mut self, ids: &[u64]) {
        if ids.len() == self.blocks.len() {
            self.blocks.iter_mut().zip(ids).for_each(|(b, i)| b.id = *i);
        }
    }

    /// Añade una petición al final y devuelve su identificador.
    pub fn add(&mut self, req: Req) -> u64 {
        let id = next_id();
        self.blocks.push(Block { id, has_sep: true, raw: String::new(), req: Some(req), dirty: true });
        id
    }

    /// Cuántas peticiones cambiaría `add_token`.
    pub fn count_token(&self) -> usize {
        self.blocks.iter().filter_map(|b| b.req.as_ref()).filter(|r| r.wants_token()).count()
    }

    /// Añade el token a todas las peticiones que lo admiten. Quedan sin guardar.
    pub fn add_token(&mut self) {
        for b in &mut self.blocks {
            if let Some(r) = b.req.as_mut().filter(|r| r.wants_token()) {
                r.add_token();
                b.dirty = true;
            }
        }
    }

    /// Quita una petición y conserva sus variables de archivo.
    pub fn delete(&mut self, i: usize, keep: String) {
        let b = &mut self.blocks[i];
        if keep.is_empty() {
            self.blocks.remove(i);
        } else {
            b.raw = format!("{}{keep}\n", if b.has_sep { "###\n" } else { "" });
            b.req = None;
            b.dirty = false;
        }
        self.removed = true;
    }

    /// Variables `@nombre = valor` de todo el archivo.
    pub fn vars(&self) -> Vec<(String, String)> {
        let all = self.blocks.iter().flat_map(|b| match &b.req {
            Some(r) => r.notes.clone(),
            None => b.raw.lines().map(String::from).collect(),
        });
        all.filter_map(|l| {
            let (k, v) = l.trim().strip_prefix('@')?.split_once('=')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Un archivo de ejemplo con un poco de todo. Si añades algo al formato, ponlo aquí.
    const T: &str = "@baseUrl = https://localhost:7001\n\n### Login\n# nota\n# @capture token = data.token\nPOST {{baseUrl}}/api/login HTTP/1.1\nContent-Type: application/json\n# X-Off: 1\n\n{\n  \"a\": 1\n}\n\n> {% client.log(1) %}\n\n###\n{{baseUrl}}/ping\n   ?x=1\n   &y=2\n";
    fn f(t: &str) -> HttpFile {
        HttpFile::from_text(Path::new("x.http"), t.into())
    }
    #[test]
    fn parses() {
        let h = f(T);
        let r = h.blocks[1].req.as_ref().unwrap();
        assert_eq!((r.name.as_str(), r.method.as_str(), r.url.as_str()), ("Login", "POST", "{{baseUrl}}/api/login"));
        assert_eq!(r.captures, vec![("token".into(), "data.token".into())]);
        assert_eq!(r.headers.len(), 2);
        assert!(!r.headers[1].on);
        assert_eq!(r.body, "{\n  \"a\": 1\n}");
        assert!(r.tail.starts_with("> {%"));
        let g = h.blocks[2].req.as_ref().unwrap();
        assert_eq!((g.method.as_str(), g.url.as_str()), ("GET", "{{baseUrl}}/ping?x=1&y=2"));
        assert_eq!(h.vars(), vec![("baseUrl".into(), "https://localhost:7001".into())]);
    }
    #[test]
    fn untouched_is_identical() {
        for t in [T.to_string(), T.replace('\n', "\r\n"), format!("\u{feff}{T}"), T.trim_end().into()] {
            assert_eq!(f(&t).to_text(), t);
        }
    }
    #[test]
    fn edit_round_trips() {
        let mut h = f(T);
        let before = h.blocks[1].req.clone();
        h.blocks[1].dirty = true;
        let again = f(&h.to_text());
        assert_eq!(again.blocks[1].req, before);
        assert_eq!(again.blocks[2].req, h.blocks[2].req);
    }
    #[test]
    fn token_for_all() {
        let auth = "### Con cabecera\nGET http://x/a\nauthorization: Basic abc\n\n### Desactivada\nGET http://x/b\n# Authorization: Bearer {{token}}\n\n";
        let mut h = f(&format!("{auth}{T}"));
        assert_eq!(h.count_token(), 1);
        h.add_token();
        // Solo cambia la última: ni las que ya tienen Authorization ni el login.
        assert_eq!(h.blocks.iter().filter(|b| b.dirty).count(), 1);
        assert!(h.to_text().starts_with(auth));
        let again = f(&h.to_text());
        let last = again.blocks.last().unwrap().req.as_ref().unwrap();
        assert_eq!(last.headers, vec![Header { on: true, name: "Authorization".into(), value: "Bearer {{token}}".into() }]);
        // Repetirlo no añade otra cabecera.
        assert_eq!(h.count_token(), 0);
    }
    #[test]
    fn first_block_without_separator() {
        let mut h = f("@h = http://x\nGET {{h}}/a");
        h.blocks[0].req.as_mut().unwrap().name = "Uno".into();
        h.blocks[0].dirty = true;
        h.add(Req { name: "Dos".into(), method: "GET".into(), url: "{{h}}/b".into(), ..Default::default() });
        let g = f(&h.to_text());
        assert_eq!(g.blocks.len(), 2);
        assert_eq!(g.blocks[0].req.as_ref().unwrap().name, "Uno");
        assert_eq!(g.vars().len(), 1);
    }
}
