//! La ventana. Léelo el último: es el más largo, pero casi todo es interfaz.
//!
//! CÓMO FUNCIONA LA INTERFAZ (lo más distinto de Blazor)
//! egui es de "modo inmediato": no hay componentes ni eventos guardados. La función
//! `update` se ejecuta en cada repintado y vuelve a describir la ventana entera:
//!
//!     if ui.button("Nueva").clicked() { ... }
//!
//! dibuja el botón y, a la vez, pregunta si se acaba de pulsar. No hay
//! StateHasChanged ni @bind: se cambian los datos y el siguiente repintado los enseña.
//!
//! MAPA
//!   App            todos los datos de la aplicación
//!   update         se ejecuta en cada repintado; reparte el trabajo
//!   sidebar        panel izquierdo        editor     panel central
//!   response       panel de respuesta     dialogs    ventanas emergentes
//!   build/send     preparar y enviar      receive    recoger la respuesta
//!   refresh        releer los archivos    save_file  guardar
//!
//! El camino de una petición:
//!   Ctrl+Enter -> send -> build -> (otro hilo) client::send -> canal -> receive

// `mod` incluye los otros archivos; `use` es el `using` de C#.
mod client;
mod curl;
mod http_file;
mod theme;
mod vars;

use client::{Incoming, Outgoing};
use eframe::egui::{self, text::LayoutJob, Align, Color32, FontId, Key, Layout, Modifiers, RichText, TextFormat};
use http_file::{Header, HttpFile, Req, METHODS};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use theme::Theme;
use vars::{Envs, Vars};

/// Caracteres de la respuesta que se pintan como máximo, para no ralentizar la ventana.
const SHOWN: usize = 400_000;

/// Archivos del proyecto, sin entrar en carpetas generadas.
/// `want` es la condición que debe cumplir cada archivo, como un Func<Path, bool>.
pub fn walk(root: &Path, want: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    // Función dentro de otra, que se llama a sí misma para cada subcarpeta.
    fn go(d: &Path, depth: u8, want: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let (p, n) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                if depth < 7 && !n.starts_with('.') && !["bin", "obj", "node_modules", "target", "packages"].contains(&n.as_str()) {
                    go(&p, depth + 1, want, out);
                }
            } else if want(&p) {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    go(root, 0, want, &mut out);
    out.sort();
    out
}

fn is_http(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "http" || e == "rest")
}
fn is_env(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n == "http-client.env.json" || n == "http-client.private.env.json")
}
fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}
fn config_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("recado/config.json")
}

/// Una respuesta lista para mostrar: `text` es el contenido, `job` el mismo texto con
/// colores, `cut` si se ha recortado y `note` el aviso de las capturas.
struct Shown {
    r: Result<Incoming, String>,
    url: String,
    text: String,
    job: LayoutJob,
    cut: bool,
    binary: bool,
    note: String,
}

/// Las pestañas del editor. Un enum normal, como los de C#.
#[derive(PartialEq, Clone, Copy)]
enum Tab { Body, Headers, Vars }

/// La ventana emergente abierta. Los enum de Rust pueden llevar datos en cada caso:
/// Curl guarda el texto pegado y el error; Delete, qué petición se va a borrar.
enum Dialog { None, Folder(String), Curl(String, String), Conflict(usize), Quit, Delete(u64), Token }

/// Todo el estado de la aplicación. No hay variables globales.
///   sel        petición seleccionada (su identificador)
///   session    variables capturadas, como el token; solo viven en memoria
///   responses  la última respuesta de cada petición
///   pending    las que se están enviando: número de envío y hora de inicio
///   tx / rx    los dos extremos del canal por el que vuelven las respuestas
///   filter     texto del buscador
///   msg        mensaje de la barra inferior: texto, si es error y cuándo salió
struct App {
    root: Option<PathBuf>,
    files: Vec<HttpFile>,
    envs: Envs,
    env: String,
    session: Vars,
    sel: Option<u64>,
    tab: Tab,
    res_headers: bool,
    responses: HashMap<u64, Shown>,
    pending: HashMap<u64, (u64, Instant)>,
    seq: u64,
    tx: Sender<(u64, u64, String, Result<Incoming, String>)>,
    rx: Receiver<(u64, u64, String, Result<Incoming, String>)>,
    filter: String,
    msg: Option<(String, bool, Instant)>,
    dialog: Dialog,
    theme: Theme,
    checked: Instant,
    focus_url: bool,
    quitting: bool,
}

impl App {
    /// El constructor. En Rust es una función normal que por costumbre se llama `new`.
    fn new(cc: &eframe::CreationContext, arg: Option<PathBuf>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let theme = Theme::read();
        theme.apply(&cc.egui_ctx);
        let cfg: Value = std::fs::read_to_string(config_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        // Un canal entre hilos, como System.Threading.Channels.
        let (tx, rx) = channel();
        let mut a = App {
            root: None, files: vec![], envs: Envs::default(), env: cfg["env"].as_str().unwrap_or("").into(),
            session: Vars::new(), sel: None, tab: Tab::Body, res_headers: false, responses: HashMap::new(),
            pending: HashMap::new(), seq: 0, tx, rx, filter: String::new(), msg: None, dialog: Dialog::None,
            theme, checked: Instant::now(), focus_url: false, quitting: false,
        };
        if let Some(p) = arg.or_else(|| cfg["root"].as_str().map(PathBuf::from)).filter(|p| p.is_dir()) {
            a.open(p);
        }
        a
    }

    /// Muestra un mensaje abajo. `impl Into<String>` acepta tanto &str como String.
    fn say(&mut self, t: impl Into<String>, bad: bool) {
        self.msg = Some((t.into(), bad, Instant::now()));
    }

    /// Guarda el proyecto y el entorno para la próxima vez. `let _ =` significa
    /// "sé que puede fallar y no me importa".
    fn remember(&self) {
        let p = config_path();
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, json!({"root": self.root, "env": self.env}).to_string());
    }

    /// Abre un proyecto y olvida todo lo del anterior.
    fn open(&mut self, p: PathBuf) {
        let p = p.canonicalize().unwrap_or(p);
        self.files.clear();
        self.responses.clear();
        self.pending.clear();
        self.session.clear();
        self.sel = None;
        self.root = Some(p);
        self.refresh();
        self.sel = self.files.iter().flat_map(|f| &f.blocks).find(|b| b.req.is_some()).map(|b| b.id);
        self.remember();
    }

    /// Recoge los cambios hechos en Rider sin pisar lo que haya sin guardar.
    /// Se llama al abrir un proyecto y cada vez que la ventana recupera el foco.
    fn refresh(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let found = walk(&root, &|p| is_http(p) || is_env(p));
        // `partition` reparte la lista en dos según la condición.
        let (env_files, http): (Vec<_>, Vec<_>) = found.into_iter().partition(|p| is_env(p));
        let (envs, errors) = Envs::load(&env_files);
        self.envs = envs;
        if !self.envs.0.contains_key(&self.env) {
            self.env = self.envs.0.keys().find(|k| k.eq_ignore_ascii_case("dev")).or(self.envs.0.keys().next()).cloned().unwrap_or_default();
        }
        if let Some(e) = errors.first() {
            self.say(e.clone(), true);
        }
        // Fuera los archivos que ya no existen, salvo que tengan cambios sin guardar.
        self.files.retain(|f| f.dirty() || http.contains(&f.path));
        for p in http {
            let old = self.files.iter().position(|f| f.path == p);
            if old.is_some_and(|i| self.files[i].dirty()) {
                continue;
            }
            match HttpFile::load(&p) {
                Ok(mut n) => match old {
                    Some(i) if self.files[i].disk == n.disk => {}
                    Some(i) => {
                        let ids: Vec<u64> = self.files[i].blocks.iter().map(|b| b.id).collect();
                        n.keep_ids(&ids);
                        self.files[i] = n;
                    }
                    None => self.files.push(n),
                },
                Err(e) => self.say(format!("{}: {e}", p.display()), true),
            }
        }
        self.files.sort_by(|a, b| a.path.cmp(&b.path));
    }

    /// Dónde está una petición: (número de archivo, número de bloque).
    /// Se usan posiciones en vez de guardar referencias porque Rust no deja tener una
    /// referencia a un dato de `self` mientras se modifica `self`.
    fn find(&self, id: u64) -> Option<(usize, usize)> {
        self.files.iter().enumerate().find_map(|(f, x)| x.blocks.iter().position(|b| b.id == id).map(|b| (f, b)))
    }

    /// Prioridad: capturadas, entorno y, por último, las del archivo.
    fn vars_for(&self, file: usize) -> Vars {
        // Cada `extend` pisa lo anterior, así que el último es el que manda.
        let mut v: Vars = self.files[file].vars().into_iter().collect();
        if let Some(e) = self.envs.0.get(&self.env) {
            v.extend(e.clone());
        }
        v.extend(self.session.clone());
        v
    }

    /// Prepara el envío: sustituye variables y valida. No envía nada, y por eso
    /// también sirve para "Copiar como curl".
    fn build(&self, id: u64) -> Result<Outgoing, String> {
        let (f, b) = self.find(id).ok_or("No hay ninguna petición abierta.")?;
        let r = self.files[f].blocks[b].req.as_ref().ok_or("No hay ninguna petición abierta.")?;
        let vars = self.vars_for(f);
        let mut missing = vec![];
        // Lambda que sustituye las variables y apunta en `missing` las que faltan.
        let mut go = |t: &str| {
            let (o, m) = vars::resolve(t, &vars);
            m.into_iter().for_each(|x| if !missing.contains(&x) { missing.push(x) });
            o
        };
        let mut url = go(r.url.trim());
        let mut headers: Vec<(String, String)> =
            r.headers.iter().filter(|h| h.on && !h.name.trim().is_empty()).map(|h| (go(h.name.trim()), go(h.value.trim()))).collect();
        // Un cuerpo "< datos.json" significa "envía ese archivo", como en Rider.
        let body = match r.body.trim().strip_prefix("< ") {
            Some(p) if !p.contains('\n') => {
                let p = self.files[f].path.parent().unwrap_or(Path::new(".")).join(go(p.trim()));
                std::fs::read(&p).map_err(|e| format!("No se puede leer {}: {e}", p.display()))?
            }
            _ => go(&r.body).into_bytes(),
        };
        if !missing.is_empty() {
            return Err(format!("Falta el valor de: {}\n\nDefínelo en el entorno, o envía antes la petición que lo captura.", missing.join(", ")));
        }
        if url.is_empty() {
            return Err("Escribe una dirección.".into());
        }
        if !url.contains("://") {
            url = format!("{}{url}", if client::is_local(&format!("http://{url}")) { "http://" } else { "https://" });
        }
        url = url.replace(' ', "%20");
        // Si el cuerpo parece JSON y no se ha indicado el tipo, se pone solo.
        if matches!(body.iter().find(|c| !c.is_ascii_whitespace()), Some(b'{' | b'['))
            && !headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-type"))
        {
            headers.push(("Content-Type".into(), "application/json".into()));
        }
        Ok(Outgoing { method: r.method.clone(), url, headers, body })
    }

    /// Lanza la petición en otro hilo, para que la ventana siga respondiendo.
    fn send(&mut self, ctx: &egui::Context) {
        let Some(id) = self.sel else { return };
        if self.pending.contains_key(&id) {
            return;
        }
        match self.build(id) {
            Err(e) => {
                let s = self.show_response(Err(e), String::new());
                self.responses.insert(id, s);
            }
            Ok(o) => {
                self.seq += 1;
                // Copias para el otro hilo. `move` (abajo) se las entrega: a partir de ahí
                // son suyas. Así Rust impide que dos hilos toquen el mismo dato a la vez.
                let (seq, tx, ctx) = (self.seq, self.tx.clone(), ctx.clone());
                self.pending.insert(id, (seq, Instant::now()));
                std::thread::spawn(move || {
                    let r = client::send(&o);
                    let _ = tx.send((id, seq, o.url, r));
                    ctx.request_repaint();
                });
            }
        }
    }

    /// Convierte lo recibido en algo para mostrar: si es JSON, lo ordena.
    fn show_response(&self, r: Result<Incoming, String>, url: String) -> Shown {
        let mut s = Shown { r, url, text: String::new(), job: LayoutJob::default(), cut: false, binary: false, note: String::new() };
        if let Ok(i) = &s.r {
            match std::str::from_utf8(&i.body) {
                Err(_) => s.binary = true,
                Ok(t) => {
                    s.text = match serde_json::from_str::<Value>(t) {
                        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| t.into()),
                        Err(_) => t.into(),
                    }
                }
            }
        }
        self.paint(&mut s);
        s
    }

    /// Colorea el texto. Está aparte porque se repite al cambiar el tema de Omarchy.
    fn paint(&self, s: &mut Shown) {
        let mut end = s.text.len().min(SHOWN);
        // Una ñ ocupa 2 bytes: retrocede para no cortar una letra por la mitad.
        while !s.text.is_char_boundary(end) {
            end -= 1;
        }
        s.cut = end < s.text.len();
        s.job = highlight(&s.text[..end], &self.theme);
    }

    /// Recoge las respuestas que hayan llegado. Se llama en cada repintado.
    fn receive(&mut self) {
        while let Ok((id, seq, url, r)) = self.rx.try_recv() {
            // Si se canceló o se volvió a enviar, esta respuesta ya no interesa.
            if self.pending.get(&id).map(|p| p.0) != Some(seq) {
                continue;
            }
            self.pending.remove(&id);
            let mut s = self.show_response(r, url);
            let caps = self.find(id).and_then(|(f, b)| self.files[f].blocks[b].req.as_ref()).map(|r| r.captures.clone()).unwrap_or_default();
            if let Ok(i) = &s.r {
                // Capturas: solo si ha ido bien, guarda los datos pedidos en `session`.
                if (200..300).contains(&i.status) {
                    let v = serde_json::from_slice::<Value>(&i.body).unwrap_or(Value::Null);
                    let (mut ok, mut no) = (vec![], vec![]);
                    for (k, p) in caps.iter().filter(|c| !c.0.is_empty()) {
                        match vars::json_path(&v, p) {
                            Some(x) => { self.session.insert(k.clone(), x); ok.push(k.clone()) }
                            None => no.push(format!("{k} ({p})")),
                        }
                    }
                    if !ok.is_empty() { s.note = format!("Guardado: {}", ok.join(", ")); }
                    if !no.is_empty() { s.note = format!("{} No está en la respuesta: {}", s.note, no.join(", ")).trim().into(); }
                }
            }
            self.responses.insert(id, s);
        }
    }

    /// Guarda un archivo. Si ha cambiado en el disco, pregunta antes (salvo `force`).
    /// Devuelve si se ha guardado.
    fn save_file(&mut self, f: usize, force: bool) -> bool {
        let disk = std::fs::read_to_string(&self.files[f].path).unwrap_or_default();
        if !force && disk != self.files[f].disk {
            self.dialog = Dialog::Conflict(f);
            return false;
        }
        if let Some(d) = self.files[f].path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match self.files[f].save() {
            Ok(()) => { self.say("Guardado", false); true }
            Err(e) => { self.say(format!("No se ha podido guardar: {e}"), true); false }
        }
    }

    /// `all` se detiene en el primero que falle.
    fn save_all(&mut self) -> bool {
        (0..self.files.len()).all(|f| !self.files[f].dirty() || self.save_file(f, false))
    }

    /// Añade una petición al archivo abierto o crea la primera colección.
    fn add(&mut self, mut req: Req) {
        let Some(root) = self.root.clone() else { return };
        let f = match self.sel.and_then(|id| self.find(id)).map(|x| x.0).or((!self.files.is_empty()).then_some(0)) {
            Some(f) => f,
            None => {
                let name = root.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or("api".into());
                // La dirección que se pone al crear la primera colección de un proyecto.
                let base = vars::launch_url(&root).unwrap_or("https://localhost:5001".into());
                let mut file = HttpFile::from_text(&root.join("http").join(format!("{name}.http")), format!("@baseUrl = {base}\n\n"));
                file.disk.clear();
                self.files.push(file);
                self.files.len() - 1
            }
        };
        if req.url.is_empty() {
            let base = self.vars_for(f).keys().find(|k| *k == "baseUrl").or(self.vars_for(f).keys().find(|k| k.to_lowercase().contains("hostaddress"))).cloned();
            // En format!, {{ escribe una llave: esto produce "{{baseUrl}}/".
            req.url = base.map(|b| format!("{{{{{b}}}}}/")).unwrap_or_default();
        }
        self.sel = Some(self.files[f].add(req));
        self.focus_url = true;
    }

    fn new_request(&mut self) {
        self.add(Req { name: "Nueva petición".into(), method: "GET".into(), ..Default::default() });
    }

    /// Panel izquierdo: proyecto, botones, buscador y lista de peticiones.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let t = self.theme.clone();
        let root = self.root.clone().unwrap_or_default();
        ui.horizontal(|ui| {
            let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Abrir…").on_hover_text("Cambiar de proyecto (Ctrl+O)").clicked() {
                    self.dialog = Dialog::Folder(root.display().to_string());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).size(17.0).strong()).truncate()).on_hover_text(root.display().to_string());
                });
            });
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Nueva").on_hover_text("Ctrl+N").clicked() { self.new_request(); }
            if ui.button("Pegar curl").on_hover_text("Crear una petición a partir de un comando curl").clicked() {
                self.dialog = Dialog::Curl(String::new(), String::new());
            }
            if ui.add_enabled(!self.files.is_empty(), egui::Button::new("Token a todas")).on_hover_text("Añadir Authorization: Bearer {{token}} a todas las peticiones del proyecto").clicked() {
                if self.files.iter().any(|f| f.count_token() > 0) {
                    self.dialog = Dialog::Token;
                } else {
                    self.say("No hay peticiones a las que añadir el token", false);
                }
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Buscar petición").margin(egui::Margin::symmetric(8, 5)).desired_width(f32::INFINITY));
        ui.add_space(4.0);
        let q = self.filter.to_lowercase();
        // Dentro del bucle se está leyendo `self.files`, así que se apunta lo
        // pulsado y se aplica al terminar. Verás este truco en varios sitios.
        let mut pick = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for f in &self.files {
                let rows: Vec<_> = f.blocks.iter().filter_map(|b| b.req.as_ref().map(|r| (b, r)))
                    .filter(|(_, r)| q.is_empty() || format!("{} {} {}", r.name, r.method, r.url).to_lowercase().contains(&q)).collect();
                if rows.is_empty() && !q.is_empty() { continue; }
                let rel = f.path.strip_prefix(&root).unwrap_or(&f.path).display().to_string();
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(format!("{rel}{}", if f.dirty() { "  (sin guardar)" } else { "" })).small().color(t.dim)).truncate()).on_hover_text(&rel);
                for (b, r) in rows {
                    let on = self.sel == Some(b.id);
                    // Cada fila se dibuja a mano: reserva el hueco, pinta el fondo, el
                    // método y el nombre.
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                    if on || resp.hovered() {
                        ui.painter().rect_filled(rect, 4.0, if on { t.sel } else { t.raised });
                    }
                    let m = if r.method == "DELETE" { "DEL" } else if r.method == "OPTIONS" { "OPT" } else { &r.method };
                    ui.painter().text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, m, FontId::monospace(12.0), if on { t.fg } else { t.method(&r.method) });
                    let label = if r.name.is_empty() { &r.url } else { &r.name };
                    let label = if b.dirty { format!("{label} *") } else { label.clone() };
                    let mut job = LayoutJob::simple_singleline(label.clone(), FontId::proportional(14.0), t.fg);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 66.0);
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(egui::pos2(rect.left() + 58.0, rect.center().y - g.size().y / 2.0), g, t.fg);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, format!("{} {label}", r.method)));
                    if resp.on_hover_text(format!("{} {}", r.method, r.url)).clicked() { pick = Some(b.id); }
                }
            }
            if self.files.is_empty() {
                ui.label(RichText::new("Este proyecto aún no tiene archivos .http. Pulsa «Nueva» y se creará el primero en la carpeta http.").color(t.dim));
            }
        });
        if pick.is_some() { self.sel = pick; }
    }

    /// Panel central. `f` y `b` dicen qué petición: archivo y bloque.
    fn editor(&mut self, ui: &mut egui::Ui, f: usize, b: usize) {
        let t = self.theme.clone();
        let id = self.files[f].blocks[b].id;
        let busy = self.pending.get(&id).map(|p| p.1);
        let vars = self.vars_for(f);
        let focus = std::mem::take(&mut self.focus_url);
        // Lo que se pulse se apunta aquí y se ejecuta al final de la función:
        // mientras `r` esté prestado para editarlo, no se puede usar `self` entero.
        let (mut send, mut cancel, mut copy, mut dup, mut del) = (false, false, false, false, false);
        let mut tab = self.tab;
        let block = &mut self.files[f].blocks[b];
        let Some(r) = block.req.as_mut() else { return };
        // Copia para saber, al final, si se ha cambiado algo.
        let before = r.clone();

        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("Más", |ui| {
                    copy = ui.button("Copiar como curl").clicked();
                    dup = ui.button("Duplicar").clicked();
                    del = ui.button("Eliminar…").clicked();
                });
                ui.add(egui::TextEdit::singleline(&mut r.name).id_salt("name").hint_text("Nombre de la petición").font(FontId::proportional(18.0)).frame(false).desired_width(f32::INFINITY));
            });
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("method").width(92.0)
                .selected_text(RichText::new(&r.method).monospace().color(t.method(&r.method)))
                .show_ui(ui, |ui| for m in METHODS {
                    ui.selectable_value(&mut r.method, m.into(), RichText::new(m).monospace().color(t.method(m)));
                });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy.is_some() {
                    cancel = ui.add(egui::Button::new("Cancelar").min_size(egui::vec2(88.0, 30.0))).clicked();
                } else {
                    let btn = egui::Button::new(RichText::new("Enviar").color(t.on_accent()).strong()).fill(t.accent).min_size(egui::vec2(88.0, 30.0));
                    send = ui.add(btn).on_hover_text("Ctrl+Enter").clicked();
                }
                let e = ui.add(egui::TextEdit::singleline(&mut r.url).id(egui::Id::new("url")).font(egui::TextStyle::Monospace).hint_text("{{baseUrl}}/api/…").margin(egui::Margin::symmetric(8, 7)).desired_width(f32::INFINITY));
                if focus { e.request_focus(); }
                send |= e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && busy.is_none();
            });
        });
        if r.url.contains("{{") {
            let (u, missing) = vars::resolve(&r.url, &vars);
            let (txt, col) = if missing.is_empty() { (u, t.dim) } else { (format!("Falta el valor de: {}", missing.join(", ")), t.yellow) };
            ui.add(egui::Label::new(RichText::new(txt).small().color(col)).truncate());
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let n = r.headers.iter().filter(|h| h.on).count();
            for (k, l) in [(Tab::Body, "Cuerpo".to_string()), (Tab::Headers, if n > 0 { format!("Cabeceras ({n})") } else { "Cabeceras".into() }), (Tab::Vars, "Variables".into())] {
                ui.selectable_value(&mut tab, k, l);
            }
            if tab == Tab::Body {
                if ui.add_enabled(!r.body.trim().is_empty(), egui::Button::new("Ordenar JSON")).clicked() {
                    match serde_json::from_str::<Value>(&r.body) {
                        Ok(v) => r.body = serde_json::to_string_pretty(&v).unwrap_or_default(),
                        Err(e) => self.msg = Some((format!("El JSON tiene un error: línea {}, columna {}", e.line(), e.column()), true, Instant::now())),
                    }
                }
            }
        });
        egui::ScrollArea::vertical().id_salt(("editor", id)).auto_shrink(false).show(ui, |ui| match tab {
            Tab::Body => {
                // El "layouter" decide cómo se pinta el texto: aquí, con colores.
                let mut lay = |ui: &egui::Ui, s: &dyn egui::TextBuffer, w: f32| {
                    let mut j = highlight(s.as_str(), &t);
                    j.wrap.max_width = w;
                    ui.fonts_mut(|f| f.layout_job(j))
                };
                let h = ui.available_height();
                ui.add(egui::TextEdit::multiline(&mut r.body).id_salt(("body", id)).code_editor().hint_text("{ }").margin(8).min_size(egui::vec2(0.0, h)).desired_width(f32::INFINITY).layouter(&mut lay));
            }
            Tab::Headers => {
                let mut kill = None;
                for (i, h) in r.headers.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut h.on, "").on_hover_text("Enviar esta cabecera");
                        ui.add(egui::TextEdit::singleline(&mut h.name).font(egui::TextStyle::Monospace).hint_text("Nombre").desired_width(170.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Quitar").clicked() { kill = Some(i); }
                            ui.add(egui::TextEdit::singleline(&mut h.value).font(egui::TextStyle::Monospace).hint_text("Valor").desired_width(f32::INFINITY));
                        });
                    });
                }
                if let Some(i) = kill { r.headers.remove(i); }
                ui.horizontal(|ui| {
                    if ui.button("Añadir cabecera").clicked() { r.headers.push(Header { on: true, name: String::new(), value: String::new() }); }
                    if !r.headers.iter().any(|h| h.name.trim().eq_ignore_ascii_case("authorization")) && ui.button("Añadir token").on_hover_text("Authorization: Bearer {{token}}").clicked() {
                        r.add_token();
                    }
                });
            }
            Tab::Vars => {
                ui.label("Guardar datos de la respuesta");
                ui.label(RichText::new("Por ejemplo, variable «token» con el campo «data.token» del login. Después úsala como {{token}}.").small().color(t.dim));
                let mut kill = None;
                for (i, (k, p)) in r.captures.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(k).font(egui::TextStyle::Monospace).hint_text("variable").desired_width(170.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Quitar").clicked() { kill = Some(i); }
                            ui.add(egui::TextEdit::singleline(p).font(egui::TextStyle::Monospace).hint_text("campo del JSON").desired_width(f32::INFINITY));
                        });
                    });
                }
                if let Some(i) = kill { r.captures.remove(i); }
                if ui.button("Añadir captura").clicked() { r.captures.push((String::new(), String::new())); }
                ui.add_space(10.0);
                ui.label("Variables disponibles");
                egui::Grid::new("vars").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| for (k, v) in &vars {
                    ui.label(RichText::new(k).monospace().color(t.cyan));
                    let l = k.to_lowercase();
                    // Oculta en pantalla lo que parezca una contraseña o un token.
                    let hide = ["pass", "token", "secret", "key", "contra", "clave"].iter().any(|w| l.contains(w));
                    ui.add(egui::Label::new(RichText::new(if hide { "••••••" } else { v }).monospace()).truncate());
                    ui.end_row();
                });
            }
        });
        self.tab = tab;
        let block = &mut self.files[f].blocks[b];
        let r = block.req.clone().unwrap();
        // `|=` solo puede pasar de false a true: queda marcado hasta guardar.
        block.dirty |= r != before;
        if cancel { self.pending.remove(&id); }
        if send { self.send(ui.ctx()); }
        if copy {
            match self.build(id) {
                Ok(o) => { ui.ctx().copy_text(curl::export(&o)); self.say("Comando curl copiado", false) }
                Err(e) => self.say(e.lines().next().unwrap_or("").to_string(), true),
            }
        }
        if dup { self.add(Req { name: format!("{} (copia)", r.name), ..r }); }
        if del { self.dialog = Dialog::Delete(id); }
    }

    /// Panel de respuesta: esperando, vacío, error o resultado, en ese orden.
    fn response(&mut self, ui: &mut egui::Ui, id: u64) {
        ui.set_min_size(ui.available_size());
        let t = self.theme.clone();
        if let Some((_, start)) = self.pending.get(&id) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Esperando respuesta… {:.1} s", start.elapsed().as_secs_f32()));
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        let mut heads = self.res_headers;
        let mut said = None;
        let Some(s) = self.responses.get(&id) else {
            ui.centered_and_justified(|ui| ui.label(RichText::new("Pulsa Enviar para ver aquí la respuesta.").color(t.dim)));
            return;
        };
        let i = match &s.r {
            Err(e) => {
                let (a, b) = e.split_once("\n\n").unwrap_or((e, ""));
                ui.label(RichText::new(a).size(16.0).color(t.red));
                ui.add(egui::Label::new(RichText::new(b).color(t.dim)).wrap());
                return;
            }
            Ok(i) => i,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} {}", i.status, i.reason)).size(17.0).strong().color(t.status(i.status)));
            ui.label(RichText::new(format!("{} ms", i.elapsed.as_millis())).color(t.dim));
            ui.label(RichText::new(size(i.body.len())).color(t.dim));
            ui.selectable_value(&mut heads, false, "Cuerpo");
            ui.selectable_value(&mut heads, true, format!("Cabeceras ({})", i.headers.len()));
            if !s.binary && !i.body.is_empty() && ui.button("Copiar").clicked() {
                ui.ctx().copy_text(s.text.clone());
                said = Some(("Respuesta copiada".to_string(), false));
            }
            if s.binary && ui.button("Guardar en Descargas").clicked() {
                said = Some(save_download(&s.url, &i.body));
            }
        });
        if !s.note.is_empty() { ui.label(RichText::new(&s.note).color(t.cyan)); }
        if s.cut { ui.label(RichText::new("La respuesta es muy larga: se muestra solo el principio. «Copiar» la copia entera.").color(t.yellow)); }
        if (300..400).contains(&i.status) { ui.label(RichText::new("Es una redirección. Recado no la sigue: mira la cabecera location.").color(t.blue)); }
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt(("res", id, heads)).auto_shrink(false).show(ui, |ui| {
            if heads {
                egui::Grid::new("rh").num_columns(2).spacing([16.0, 5.0]).show(ui, |ui| for (k, v) in &i.headers {
                    ui.label(RichText::new(k).monospace().color(t.cyan));
                    ui.add(egui::Label::new(RichText::new(v).monospace()).wrap());
                    ui.end_row();
                });
            } else if s.binary {
                ui.label("La respuesta no es texto.");
            } else if i.body.is_empty() {
                ui.label(RichText::new("La respuesta no tiene contenido.").color(t.dim));
            } else {
                let mut txt = s.job.text.as_str();
                let mut lay = |ui: &egui::Ui, _: &dyn egui::TextBuffer, w: f32| {
                    let mut j = s.job.clone();
                    j.wrap.max_width = w;
                    ui.fonts_mut(|f| f.layout_job(j))
                };
                let h = ui.available_height();
                ui.add(egui::TextEdit::multiline(&mut txt).id_salt(("rb", id)).code_editor().margin(8).min_size(egui::vec2(0.0, h)).desired_width(f32::INFINITY).layouter(&mut lay));
            }
        });
        self.res_headers = heads;
        if let Some((m, bad)) = said { self.say(m, bad); }
    }

    /// Caja para escribir la carpeta y lista de proyectos de Rider. Devuelve la elegida.
    /// Si tienes los proyectos en otro sitio, cambia aquí "RiderProjects".
    fn folder_picker(&mut self, ui: &mut egui::Ui, text: &mut String) -> Option<PathBuf> {
        let mut go = None;
        let e = ui.add(egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace).hint_text("/home/…/MiProyecto").margin(egui::Margin::symmetric(8, 6)).desired_width(420.0));
        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.button("Abrir carpeta").clicked() || enter {
            let p = text.trim().strip_prefix("~/").map(|r| home().join(r)).unwrap_or_else(|| PathBuf::from(text.trim()));
            if p.is_dir() { go = Some(p) } else { self.say("Esa carpeta no existe.", true) }
        }
        let dir = home().join("RiderProjects");
        let mut projects: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("RiderHome")).collect();
        projects.sort();
        if !projects.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Proyectos de Rider").color(self.theme.dim));
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| for p in projects {
                let b = egui::Button::new(p.file_name().unwrap().to_string_lossy()).min_size(egui::vec2(220.0, 30.0));
                if ui.add(b).clicked() { go = Some(p); }
            });
        }
        go
    }

    /// La ventana emergente. Saca el diálogo de `self`, lo dibuja y, si sigue
    /// abierto, lo devuelve a su sitio al terminar.
    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut d = std::mem::replace(&mut self.dialog, Dialog::None);
        if matches!(d, Dialog::None) { return; }
        let mut open = true;
        let out = egui::Modal::new("dialog".into()).frame(egui::Frame::window(&ctx.style()).inner_margin(18)).show(ctx, |ui| {
            ui.set_width(460.0);
            let title = |ui: &mut egui::Ui, s: &str| { ui.heading(s); ui.add_space(6.0); };
            match &mut d {
                Dialog::None => {}
                Dialog::Folder(p) => {
                    title(ui, "Abrir proyecto");
                    if let Some(p) = self.folder_picker(ui, p) {
                        if self.files.iter().any(HttpFile::dirty) {
                            self.say("Guarda antes los cambios (Ctrl+S).", true);
                        } else {
                            self.open(p);
                            open = false;
                        }
                    }
                }
                Dialog::Curl(text, err) => {
                    title(ui, "Pegar un comando curl");
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(text).font(egui::TextStyle::Monospace).desired_rows(7).desired_width(f32::INFINITY).hint_text("curl https://…"));
                    });
                    if !err.is_empty() { ui.colored_label(self.theme.red, err.as_str()); }
                    ui.horizontal(|ui| {
                        if ui.button("Crear petición").clicked() {
                            match curl::import(text) {
                                Ok(r) => { self.add(r); open = false }
                                Err(e) => *err = e,
                            }
                        }
                        if ui.button("Cancelar").clicked() { open = false; }
                    });
                }
                Dialog::Conflict(f) => {
                    title(ui, "El archivo ha cambiado en el disco");
                    ui.label("Otro programa, quizá Rider, lo ha modificado desde que lo abriste.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Descartar lo mío y recargar").clicked() {
                            match HttpFile::load(&self.files[*f].path) {
                                Ok(n) => self.files[*f] = n,
                                Err(e) => self.say(e.to_string(), true),
                            }
                            open = false;
                        }
                        if ui.button("Guardar lo mío").clicked() { self.save_file(*f, true); open = false; }
                        if ui.button("Cancelar").clicked() { open = false; }
                    });
                }
                Dialog::Delete(id) => {
                    title(ui, "¿Eliminar esta petición?");
                    ui.label("Se quitará del archivo cuando guardes.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Eliminar").clicked() {
                            if let Some((f, b)) = self.find(*id) {
                                // Las variables @x del bloque siguen haciendo falta.
                                let keep: String = self.files[f].blocks[b].req.iter().flat_map(|r| &r.notes).filter(|n| n.trim().starts_with('@')).map(|n| format!("{n}\n")).collect();
                                self.files[f].delete(b, keep);
                                self.sel = None;
                            }
                            open = false;
                        }
                        if ui.button("Cancelar").clicked() { open = false; }
                    });
                }
                Dialog::Token => {
                    title(ui, "¿Añadir el token a todas las peticiones?");
                    let n: usize = self.files.iter().map(HttpFile::count_token).sum();
                    ui.label(format!("Peticiones que cambiarán: {n}. Se les añadirá esta cabecera:"));
                    ui.label(RichText::new("Authorization: Bearer {{token}}").monospace().color(self.theme.cyan));
                    ui.add_space(6.0);
                    ui.label(RichText::new("No cambian las que ya tienen Authorization ni la que captura el token. Si alguna va a un servidor ajeno, quítasela antes de enviarla. No se escribe en los archivos hasta que guardes.").small().color(self.theme.dim));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Añadir").clicked() {
                            self.files.iter_mut().for_each(HttpFile::add_token);
                            self.say(format!("Token añadido. Peticiones cambiadas: {n}"), false);
                            open = false;
                        }
                        if ui.button("Cancelar").clicked() { open = false; }
                    });
                }
                Dialog::Quit => {
                    title(ui, "Hay cambios sin guardar");
                    ui.horizontal(|ui| {
                        if ui.button("Guardar y salir").clicked() { open = false; self.quitting = self.save_all(); }
                        if ui.button("Salir sin guardar").clicked() { open = false; self.quitting = true; }
                        if ui.button("Cancelar").clicked() { open = false; }
                    });
                }
            }
        });
        if self.quitting { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        if open && !out.should_close() && matches!(self.dialog, Dialog::None) { self.dialog = d; }
    }
}

/// `impl X for Y` es implementar una interfaz: eframe pide el método `update`.
impl eframe::App for App {
    /// El corazón de la aplicación: se ejecuta en cada repintado.
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive();
        // Cada 2 segundos mira si ha cambiado el tema de Omarchy.
        if self.checked.elapsed() > Duration::from_secs(2) {
            self.checked = Instant::now();
            let t = Theme::read();
            if t != self.theme {
                self.theme = t;
                self.theme.apply(ctx);
                let mut rs = std::mem::take(&mut self.responses);
                rs.values_mut().for_each(|s| self.paint(s));
                self.responses = rs;
            }
        }
        ctx.request_repaint_after(Duration::from_secs(2));
        // Al volver a la ventana, relee los archivos por si se editaron en Rider.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) { self.refresh(); }
        // Si se cierra con cambios sin guardar, frena el cierre y pregunta.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.files.iter().any(HttpFile::dirty) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Dialog::Quit;
        }
        if matches!(self.dialog, Dialog::None) {
            // Atajos de teclado. Para añadir uno: if key(Key::D) { ... }
            let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, k));
            if key(Key::Enter) { self.send(ctx); }
            if key(Key::S) { self.save_all(); }
            if key(Key::N) { self.new_request(); }
            if key(Key::L) { self.focus_url = true; }
            if key(Key::O) { self.dialog = Dialog::Folder(self.root.as_ref().map(|p| p.display().to_string()).unwrap_or_default()); }
        }
        let t = self.theme.clone();
        let frame = |c: Color32| egui::Frame::NONE.fill(c).inner_margin(12);
        // Sin proyecto: pantalla de inicio y nada más.
        if self.root.is_none() {
            egui::CentralPanel::default().frame(frame(t.bg)).show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.28).max(20.0));
                    ui.label(RichText::new("Recado").size(30.0).strong());
                    ui.label(RichText::new("Elige el proyecto con el que quieres trabajar.").color(t.dim));
                    ui.add_space(12.0);
                    let id = egui::Id::new("start");
                    let mut s: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                    if let Some(p) = self.folder_picker(ui, &mut s) { self.open(p); }
                    ui.data_mut(|d| d.insert_temp(id, s));
                    if let Some((m, true, _)) = &self.msg { ui.colored_label(t.red, m); }
                });
            });
            return;
        }
        // Barra inferior: entorno, mensajes y botón Guardar.
        egui::TopBottomPanel::bottom("bar").frame(egui::Frame::NONE.fill(t.deep).inner_margin(egui::Margin::symmetric(12, 5))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Entorno").small().color(t.dim));
                let old = self.env.clone();
                if self.envs.0.is_empty() {
                    ui.label(RichText::new("ninguno").small()).on_hover_text("Crea http-client.env.json junto a tus archivos .http");
                } else {
                    egui::ComboBox::from_id_salt("env").selected_text(&self.env).show_ui(ui, |ui| for k in self.envs.0.keys() {
                        ui.selectable_value(&mut self.env, k.clone(), k);
                    });
                }
                if old != self.env { self.session.clear(); self.remember(); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.files.iter().any(HttpFile::dirty) && ui.button("Guardar").on_hover_text("Ctrl+S").clicked() { self.save_all(); }
                    if let Some((m, bad, at)) = &self.msg {
                        if at.elapsed() < Duration::from_secs(if *bad { 10 } else { 3 }) {
                            ui.add(egui::Label::new(RichText::new(m).small().color(if *bad { t.red } else { t.green })).truncate());
                        }
                    }
                });
            });
        });
        egui::SidePanel::left("side").default_width(250.0).width_range(180.0..=420.0).frame(frame(t.deep)).show(ctx, |ui| self.sidebar(ui));
        let at = self.sel.and_then(|id| self.find(id)).filter(|(f, b)| self.files[*f].blocks[*b].req.is_some());
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.bg)).show(ctx, |ui| {
            let Some((f, b)) = at else {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Elige una petición, o crea una con Ctrl+N.").color(t.dim)));
                return;
            };
            let id = self.files[f].blocks[b].id;
            // Ventana ancha: respuesta a la derecha. Estrecha: debajo.
            if ui.available_width() > 860.0 {
                let w = ui.available_width();
                egui::SidePanel::right("res").default_width(w * 0.5).width_range(300.0..=(w - 340.0)).frame(frame(t.bg)).show_inside(ui, |ui| self.response(ui, id));
            } else {
                let h = ui.available_height();
                egui::TopBottomPanel::bottom("res2").resizable(true).default_height(h * 0.5).height_range(110.0..=(h - 170.0).max(111.0)).frame(frame(t.bg)).show_inside(ui, |ui| self.response(ui, id));
            }
            egui::CentralPanel::default().frame(frame(t.bg)).show_inside(ui, |ui| self.editor(ui, f, b));
        });
        self.dialogs(ctx);
    }
}

fn size(n: usize) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{:.1} KB", n as f32 / 1024.0),
        _ => format!("{:.1} MB", n as f32 / 1048576.0),
    }
}

/// Guarda una respuesta que no es texto (un PDF, una imagen) en Descargas. Limpia el
/// nombre y nunca sobrescribe: si existe, prueba con 1-, 2-...
fn save_download(url: &str, body: &[u8]) -> (String, bool) {
    let dir = [home().join("Downloads"), home().join("Descargas"), home()].into_iter().find(|d| d.is_dir()).unwrap_or_default();
    let last = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let name: String = last.chars().filter(|c| c.is_alphanumeric() || "._-".contains(*c)).collect();
    let name = if name.trim_matches('.').is_empty() { "respuesta.bin".into() } else { name.trim_start_matches('.').to_string() };
    let p = (0..).map(|i| dir.join(if i == 0 { name.clone() } else { format!("{i}-{name}") })).find(|p| !p.exists()).unwrap();
    match std::fs::write(&p, body) {
        Ok(()) => (format!("Guardado en {}", p.display()), false),
        Err(e) => (format!("No se ha podido guardar: {e}"), true),
    }
}

/// Colorea JSON; el resto del texto se muestra tal cual.
/// Recorre el texto byte a byte: cadenas, números, {{variables}} y true/false/null.
/// `plain` marca hasta dónde se ha pintado ya.
fn highlight(s: &str, t: &Theme) -> LayoutJob {
    let mut j = LayoutJob::default();
    let mut put = |a: &str, c: Color32| j.append(a, 0.0, TextFormat { font_id: FontId::monospace(13.5), color: c, ..Default::default() });
    if !s.trim_start().starts_with(['{', '[']) {
        put(s, t.fg);
        return j;
    }
    let b = s.as_bytes();
    let (mut i, mut plain) = (0, 0);
    while i < b.len() {
        let st = i;
        let c = match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' { i += if b[i] == b'\\' && i + 1 < b.len() && b[i + 1].is_ascii() { 2 } else { 1 }; }
                i = (i + 1).min(b.len());
                while !s.is_char_boundary(i) { i += 1; }
                if s[i..].trim_start_matches(' ').starts_with(':') { t.blue } else { t.green }
            }
            b'{' if b[i..].starts_with(b"{{") => {
                i = s[i..].find("}}").map_or(i + 2, |n| i + n + 2);
                t.magenta
            }
            b'-' | b'0'..=b'9' => {
                while i < b.len() && matches!(b[i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { i += 1; }
                t.yellow
            }
            b't' | b'f' | b'n' => {
                while i < b.len() && b[i].is_ascii_alphabetic() { i += 1; }
                t.magenta
            }
            _ => { i += 1; continue }
        };
        if plain < st { put(&s[plain..st], t.dim); }
        put(&s[st..i], c);
        plain = i;
    }
    if plain < s.len() { put(&s[plain..], t.dim); }
    j
}

/// El Program.cs: lee el argumento y abre la ventana.
fn main() -> eframe::Result {
    let arg = std::env::args().nth(1);
    if matches!(arg.as_deref(), Some("--version" | "-V")) {
        println!("recado {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(arg.as_deref(), Some("--help" | "-h")) {
        println!("Uso: recado [carpeta del proyecto]");
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_app_id("recado").with_title("Recado").with_inner_size([1180.0, 740.0]).with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native("recado", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, arg.map(PathBuf::from))))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highlight_keeps_text() {
        let t = Theme::parse("");
        for s in ["{\"a\\\"ñ\": \"é\", \"b\": -1.5e3, \"c\": {{x}}, \"d\": [true,null]}", "{\"sin cerrar ñ", "{\"\\", "{\"\\ñ\"}", "{{", "hola", "", "[\"a\nñ\"]"] {
            assert_eq!(highlight(s, &t).text, s);
        }
    }
}
