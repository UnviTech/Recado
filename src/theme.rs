//! Colores y fuentes del tema activo de Omarchy.
//!
//! Omarchy guarda los colores del tema en un colors.toml con líneas como
//!   background = "#2d353b"
//! De ahí salen todos los de la ventana. Sin ese archivo se usan los de Everforest.
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::collections::HashMap;
use std::sync::Arc;

/// Los colores ya calculados. deep = fondo de los paneles hundidos, raised = botones,
/// sel = selección, line = bordes, fg = texto, dim = texto secundario.
#[derive(Clone, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub deep: Color32,
    pub raised: Color32,
    pub sel: Color32,
    pub line: Color32,
    pub fg: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub red: Color32,
    pub yellow: Color32,
    pub green: Color32,
    pub blue: Color32,
    pub magenta: Color32,
    pub cyan: Color32,
}

/// Mezcla dos colores: t = 0 da el primero; t = 1, el segundo.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Lo claro que ve el ojo un color: el verde pesa más que el rojo, y este más que el azul.
fn luma(c: Color32) -> f32 {
    let f = |v: u8| (v as f32 / 255.0).powf(2.2);
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// Contraste entre dos colores, de 1 (iguales) a 21 (blanco y negro).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luma(a) + 0.05, luma(b) + 0.05);
    x.max(y) / x.min(y)
}

/// Acerca un color al del texto hasta que se lea sobre el fondo.
/// Prueba 11 mezclas y se queda con la primera que llegue a 4,5, el mínimo que
/// recomiendan las normas de accesibilidad.
fn legible(c: Color32, bg: Color32, fg: Color32) -> Color32 {
    (0..=10).map(|i| mix(c, fg, i as f32 / 10.0)).find(|x| contrast(*x, bg) >= 4.5).unwrap_or(fg)
}

impl Theme {
    /// `Self` es el tipo en el que estamos: aquí, Theme.
    pub fn read() -> Self {
        let home = std::env::var("HOME").unwrap_or_default();
        let text = std::fs::read_to_string(format!("{home}/.local/state/omarchy/current/theme/colors.toml")).unwrap_or_default();
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Self {
        let map: HashMap<&str, &str> = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim(), v.trim().split('"').nth(1).unwrap_or("")))
            .collect();
        // Busca un color por su nombre; si falta o está mal escrito, usa el valor `d`.
        // Los números 0x2d353b son colores en hexadecimal.
        let get = |k: &str, d: u32| {
            let v = map.get(k).and_then(|v| v.strip_prefix('#')).filter(|v| v.len() >= 6 && v.is_ascii());
            let n = v.and_then(|v| u32::from_str_radix(&v[..6], 16).ok()).unwrap_or(d);
            Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
        };
        let bg = get("background", 0x2d353b);
        let fg = get("foreground", 0xd3c6aa);
        let dark = luma(bg) < luma(fg);
        // Igual que `get`, pero asegurando que se lee sobre el fondo.
        let c = |k, d| legible(get(k, d), bg, fg);
        Theme {
            dark,
            bg,
            deep: mix(bg, if dark { Color32::BLACK } else { Color32::WHITE }, if dark { 0.22 } else { 0.5 }),
            raised: mix(bg, fg, 0.08),
            sel: mix(bg, get("accent", 0x7fbbb3), 0.28),
            line: mix(bg, fg, 0.16),
            fg,
            dim: legible(mix(bg, fg, 0.55), bg, fg),
            accent: c("accent", 0x7fbbb3),
            red: c("red", 0xe67e80),
            yellow: c("yellow", 0xdbbc7f),
            green: c("green", 0xa7c080),
            blue: c("blue", 0x7fbbb3),
            magenta: c("magenta", 0xd699b6),
            cyan: c("cyan", 0x83c092),
        }
    }

    /// Color de cada método. Cámbialos aquí si prefieres otros.
    pub fn method(&self, m: &str) -> Color32 {
        match m {
            "GET" => self.green,
            "POST" => self.yellow,
            "PUT" | "PATCH" => self.blue,
            "DELETE" => self.red,
            _ => self.magenta,
        }
    }

    /// Color según el código de respuesta. 200..=299 es un rango que incluye el 299.
    pub fn status(&self, s: u16) -> Color32 {
        match s {
            200..=299 => self.green,
            300..=399 => self.blue,
            400..=499 => self.yellow,
            _ => self.red,
        }
    }

    /// Color del texto que va encima del botón Enviar.
    pub fn on_accent(&self) -> Color32 {
        if contrast(self.bg, self.accent) >= contrast(self.fg, self.accent) { self.bg } else { self.fg }
    }

    /// Pasa los colores a egui, la biblioteca de la ventana. Es lo más parecido a un CSS
    /// que tiene la app: colores, bordes, espacios y tamaños de letra.
    pub fn apply(&self, ctx: &egui::Context) {
        let base = if self.dark { egui::Theme::Dark } else { egui::Theme::Light };
        ctx.set_theme(base);
        let mut v = base.default_visuals();
        v.weak_text_color = Some(self.dim);
        v.panel_fill = self.bg;
        v.window_fill = self.bg;
        v.window_stroke = Stroke::new(1.0_f32, self.accent);
        v.extreme_bg_color = self.deep;
        v.text_edit_bg_color = Some(self.deep);
        v.faint_bg_color = self.raised;
        v.code_bg_color = self.deep;
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.sel;
        v.selection.stroke = Stroke::new(1.0_f32, self.accent);
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        let r = egui::CornerRadius::same(4);
        v.window_corner_radius = r;
        v.menu_corner_radius = r;
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, self.bg, self.line),
            (&mut v.widgets.inactive, self.raised, self.raised),
            (&mut v.widgets.hovered, mix(self.raised, self.fg, 0.08), self.line),
            (&mut v.widgets.active, self.sel, self.accent),
            (&mut v.widgets.open, self.raised, self.line),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, edge);
            w.fg_stroke = Stroke::new(1.0_f32, self.fg);
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        ctx.set_visuals_of(base, v);
        ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
            s.spacing.interact_size.y = 28.0;
            s.interaction.tooltip_delay = 0.4;
            // Tamaños de letra. Sube estos números si la quieres más grande.
            s.text_styles = [
                (TextStyle::Heading, FontId::proportional(20.0)),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.5)),
                (TextStyle::Monospace, FontId::monospace(13.5)),
            ]
            .into();
        });
    }
}

/// Usa las fuentes configuradas en el sistema; si no hay, las de egui.
/// Le pregunta a `fc-match` (de Linux) dónde está cada fuente y la carga.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    for (pattern, family) in [("sans-serif", FontFamily::Proportional), ("monospace", FontFamily::Monospace)] {
        let Ok(o) = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", pattern]).output() else { continue };
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        let mut l = text.lines();
        let (Some(path), idx) = (l.next(), l.next().and_then(|i| i.parse::<u32>().ok()).unwrap_or(0)) else { continue };
        let good = [".ttf", ".otf", ".ttc"].iter().any(|e| path.to_lowercase().ends_with(e));
        let Some(bytes) = good.then(|| std::fs::read(path).ok()).flatten() else { continue };
        // Las instancias de fuentes variables vienen en los 16 bits altos.
        let mut data = FontData::from_owned(bytes);
        data.index = idx & 0xffff;
        defs.font_data.insert(pattern.into(), Arc::new(data));
        defs.families.get_mut(&family).unwrap().insert(0, pattern.into());
    }
    ctx.set_fonts(defs);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_and_survives_garbage() {
        let t = Theme::parse("mode = \"dark\"\nbackground = \"#101010\"\nforeground = \"#eeeeee\"\nred = \"#200000\"");
        assert_eq!(t.bg, Color32::from_rgb(16, 16, 16));
        assert!(contrast(t.red, t.bg) >= 4.5);
        let _ = Theme::parse("background = \"#zz\"\nforeground = \"#ñññ\"\n=\n");
    }
}
