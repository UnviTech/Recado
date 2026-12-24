<div align="center">

<img src="recado.svg" alt="Logo de Recado" width="120" />

# Recado

**Cliente HTTP ligero y nativo, escrito en Rust, para tus archivos `.http`.**
<br/>
Los mismos archivos que usa Rider: edítalos en cualquiera de los dos.

<br/>

[![Rust](https://img.shields.io/badge/Rust-2021-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![egui](https://img.shields.io/badge/UI-egui%20%2F%20eframe-4B8BBE?style=for-the-badge)](https://github.com/emilk/egui)
[![Linux](https://img.shields.io/badge/Linux-Wayland%20%7C%20X11-FCC624?style=for-the-badge&logo=linux&logoColor=black)](#-instalación)
[![Licencia MIT](https://img.shields.io/badge/Licencia-MIT-green?style=for-the-badge)](#-licencia)

[![Versión](https://img.shields.io/badge/versión-0.1.0-blue?style=flat-square)](Cargo.toml)
[![Rider compatible](https://img.shields.io/badge/compatible%20con-JetBrains%20Rider-000000?style=flat-square&logo=rider&logoColor=white)](https://www.jetbrains.com/rider/)
[![TLS: rustls](https://img.shields.io/badge/TLS-rustls-orange?style=flat-square)](https://github.com/rustls/rustls)
[![Generado con IA](https://img.shields.io/badge/README-generado%20con%20IA-8A2BE2?style=flat-square&logo=anthropic&logoColor=white)](#-sobre-este-readme)

[Características](#-características) ·
[Instalación](#-instalación) ·
[Atajos](#%EF%B8%8F-atajos-de-teclado) ·
[Entornos](#-entornos-y-contraseñas) ·
[Capturas](#-guardar-el-token-del-login) ·
[Límites](#%EF%B8%8F-límites-de-esta-versión)

</div>

---

## ✨ Características

<table>
<tr>
<td width="50%" valign="top">

### 📄 Archivos `.http` de verdad
Lee y escribe `.http` y `.rest` en el formato de Rider. Nada de bases de datos ni colecciones propietarias: tus peticiones viven en Git junto a tu código.

### 🔄 Convive con Rider
Al volver a la ventana relee los archivos. Si alguien los cambió mientras editabas, te pregunta antes de pisar nada.

### 🌍 Entornos y variables
Soporta `http-client.env.json` y `http-client.private.env.json`, variables `@x = …` del archivo y `{{variables}}` en URL, cabeceras y cuerpo.

</td>
<td width="50%" valign="top">

### 🔑 Capturas de respuesta
Guarda campos del JSON (por ejemplo el token del login) y úsalos en las siguientes peticiones. Solo en memoria.

### 📋 curl de ida y vuelta
Pega un comando `curl` para crear una petición, o copia cualquier petición como `curl`.

### 🎨 Ligero y nativo
Un único binario, sin Electron. JSON coloreado, respuestas en otro hilo, y sigue en directo el tema de **Omarchy**.

</td>
</tr>
</table>

---

## 📦 Instalación

> [!NOTE]
> El instalador es para Linux y trabaja solo en tu usuario (`~/.local`). No necesita `sudo`.

```bash
./instalar.sh              # usa el programa ya compilado
./instalar.sh --compilar   # lo compila en tu equipo (necesita Rust)
./instalar.sh --quitar     # lo desinstala
```

Instala el binario en `~/.local/bin/recado`, el icono y una entrada de escritorio, así que puedes abrirlo desde el lanzador.

<details>
<summary><b>Compilar a mano con Cargo</b></summary>

```bash
cargo build --release --locked
./target/release/recado [carpeta del proyecto]
```

```bash
recado --version   # muestra la versión
recado --help      # muestra el uso
```

</details>

---

## ⌨️ Atajos de teclado

| Atajo | Acción |
|:---:|---|
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | 🚀 Enviar la petición |
| <kbd>Ctrl</kbd> + <kbd>S</kbd> | 💾 Guardar |
| <kbd>Ctrl</kbd> + <kbd>N</kbd> | ➕ Nueva petición |
| <kbd>Ctrl</kbd> + <kbd>L</kbd> | 🔗 Ir a la dirección |
| <kbd>Ctrl</kbd> + <kbd>O</kbd> | 📂 Cambiar de proyecto |

---

## 🌍 Entornos y contraseñas

Junto a tus archivos `.http`, crea **`http-client.env.json`**:

```json
{ "dev": { "email": "admin@ejemplo.local" } }
```

Las contraseñas van en **`http-client.private.env.json`**:

```json
{ "dev": { "password": "tu-contraseña" } }
```

> [!WARNING]
> Añade `http-client.private.env.json` a tu `.gitignore`. Rider usa estos mismos archivos.

**Prioridad de las variables** cuando una está en varios sitios:

```mermaid
flowchart LR
    A["🔑 Capturada de una respuesta"] -->|gana a| B["🌍 Entorno"] -->|gana a| C["📄 Variable del archivo"]
```

---

## 🔐 Guardar el token del login

En la pestaña **Variables** añade una captura, por ejemplo `token` con el campo `data.token`. En el archivo queda así:

```http
### Iniciar sesión
# @capture token = data.token
POST {{baseUrl}}/api/login
```

Después úsalo en cualquier petición:

```http
Authorization: Bearer {{token}}
```

Para no hacerlo una a una, pulsa **Token a todas** en el panel izquierdo: añade esa cabecera a todas las peticiones del proyecto, salvo a las que ya tienen `Authorization` (activada o no) y a la que captura `token`. Los archivos no cambian hasta que guardes.

> [!TIP]
> El valor solo vive en memoria: se borra al cerrar o al cambiar de entorno. Rider ve la línea `# @capture` como un comentario, así que el archivo sigue siendo compatible.

---

## 🧭 Cómo está hecho

```mermaid
flowchart LR
    K["Ctrl+Enter"] --> S["send"] --> B["build<br/><i>variables y validación</i>"]
    B --> T["hilo aparte<br/><i>client::send</i>"] --> C["canal"] --> R["receive<br/><i>capturas y pintado</i>"]
```

| Archivo | Qué hace |
|---|---|
| [`src/main.rs`](src/main.rs) | La ventana (egui en modo inmediato) y el estado de la aplicación |
| [`src/http_file.rs`](src/http_file.rs) | Lee y guarda los archivos `.http` |
| [`src/client.rs`](src/client.rs) | Envía las peticiones con `ureq` + `rustls` |
| [`src/vars.rs`](src/vars.rs) | Entornos, `{{variables}}` y rutas JSON de las capturas |
| [`src/curl.rs`](src/curl.rs) | Importar y exportar comandos `curl` |
| [`src/theme.rs`](src/theme.rs) | Colores, fuentes y tema de Omarchy |

> [!TIP]
> ¿Vienes de C#? Empieza por [`APRENDER.md`](APRENDER.md): explica el código comparándolo con .NET y Blazor.

---

## ⚠️ Límites de esta versión

- ↪️ **No sigue redirecciones**: las muestra para que veas la cabecera `location`.
- 📎 **No sube archivos** (multipart) ni admite WebSocket o gRPC.
- 📜 **No ejecuta los scripts de respuesta** de Rider (`> {% %}`), pero los conserva al guardar.
- 🔒 **Certificados sin validar solo en `localhost`**. En cualquier otro servidor los comprueba.

---

## 📄 Licencia

Distribuido bajo licencia **MIT**, según se declara en [`Cargo.toml`](Cargo.toml).

---

## 🤖 Sobre este README

> [!IMPORTANT]
> Este README se ha **generado con inteligencia artificial** (Claude, de Anthropic) a partir del código y de la documentación del proyecto ([`LEEME.md`](LEEME.md)). Se ha revisado contra el código, pero si algo no cuadra, manda el código.

<div align="center">
<br/>
<sub>Hecho con 🦀 Rust y ☕</sub>
</div>
