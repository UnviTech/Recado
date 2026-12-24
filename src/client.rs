//! Envío de peticiones.
//!
//! Es el HttpClient de la aplicación. La biblioteca `ureq` hace el trabajo de red
//! y es síncrona: aquí no hay async/await. `App::send` (main.rs) llama a esta
//! función desde otro hilo para que la ventana no se congele.
use std::time::{Duration, Instant};
use ureq::http;
use ureq::tls::{RootCerts, TlsConfig};

/// Tamaño máximo de respuesta: 50 MB.
pub const MAX_BODY: u64 = 50 * 1024 * 1024;

/// Lo que se envía, con las variables ya sustituidas. Es solo datos, como un record.
/// `derive` genera código automáticamente: Clone permite copiarla con `.clone()`
/// y Debug, mostrarla en los mensajes de los tests.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Lo que responde el servidor. Un 404 o un 500 también son un Incoming:
/// solo es error (Err) no haber podido hablar con el servidor.
#[derive(Debug)]
pub struct Incoming {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub elapsed: Duration,
}

/// ¿La dirección apunta a este mismo equipo? Interpreta la URL en lugar de buscar
/// el texto "localhost", para que https://localhost.otrositio.com no cuele.
///
/// ¡CUIDADO AL TOCARLA! De ella depende a quién se le perdona el certificado.
pub fn is_local(url: &str) -> bool {
    url.parse::<http::Uri>().ok().and_then(|u| u.host().map(str::to_lowercase)).is_some_and(|h| {
        h == "localhost" || h.ends_with(".localhost") || h == "127.0.0.1" || h == "[::1]"
    })
}

/// Envía y espera la respuesta. Bloquea hasta terminar.
pub fn send(o: &Outgoing) -> Result<Incoming, String> {
    let local = is_local(&o.url);
    // El certificado de desarrollo de .NET solo se acepta en este equipo.
    // Al no seguir redirecciones, esa excepción nunca alcanza a otro servidor.
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).disable_verification(local).build();
    // Patrón builder, como el de WebApplication.CreateBuilder.
    // `http_status_as_error(false)`: un 404 se muestra, no se trata como fallo.
    let mut cfg = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(concat!("recado/", env!("CARGO_PKG_VERSION")))
        // Tiempos máximos: para conectar y para toda la petición.
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(120)));
    if local {
        cfg = cfg.proxy(None);
    }
    let agent: ureq::Agent = cfg.build().into();
    // `b = b.header(...)`: cada llamada consume el builder y devuelve otro.
    let mut b = http::Request::builder().method(o.method.as_str()).uri(&o.url);
    for (k, v) in &o.headers {
        b = b.header(k, v);
    }
    let start = Instant::now();
    // Una lambda guardada en una variable, para usarla en las dos ramas.
    let bad = |e: http::Error| format!("La petición no es válida: {e}");
    // En Rust `if` devuelve un valor. Un GET sin cuerpo se envía sin cuerpo;
    // un POST vacío sí lo lleva, para que indique Content-Length: 0.
    let res = if o.body.is_empty() && !matches!(o.method.as_str(), "POST" | "PUT" | "PATCH") {
        agent.run(b.body(()).map_err(bad)?)
    } else {
        agent.run(b.body(o.body.clone()).map_err(bad)?)
    };
    // Si ha fallado, el `?` sale de la función con el error ya explicado.
    let mut res = res.map_err(|e| explain(&e.to_string(), &o.url))?;
    let headers = res.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let body = res.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| explain(&e.to_string(), &o.url))?;
    Ok(Incoming {
        status: res.status().as_u16(),
        reason: res.status().canonical_reason().unwrap_or("").into(),
        headers,
        body,
        elapsed: start.elapsed(),
    })
}

/// Traduce los errores de red a algo útil. Para mejorar un mensaje, añade aquí
/// otro caso buscando un trozo del texto original en inglés.
fn explain(e: &str, url: &str) -> String {
    let l = e.to_lowercase();
    let hint = if l.contains("refused") && is_local(url) {
        "Nada responde en ese puerto. ¿Está arrancada la API en Rider?"
    } else if l.contains("timeout") {
        "El servidor ha tardado demasiado en responder."
    } else if l.contains("certificate") || l.contains("tls") {
        "Problema con HTTPS. Comprueba si el puerto es de http o de https."
    } else if l.contains("host not found") || l.contains("lookup") || l.contains("resolve") {
        "No se encuentra ese servidor. Revisa la dirección."
    } else {
        "No se ha podido completar la petición."
    };
    format!("{hint}\n\nDetalle: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    /// Un servidor de mentira: acepta una conexión, responde siempre lo mismo y
    /// devuelve lo que ha recibido, para comprobar qué se envió de verdad.
    fn serve(reply: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
            let (mut all, mut b) = (vec![], [0; 4096]);
            while let Ok(n) = s.read(&mut b) {
                if n == 0 { break }
                all.extend(&b[..n]);
            }
            s.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&all).into()
        });
        (url, h)
    }
    #[test]
    fn every_method_and_body() {
        for (m, body) in [("GET", ""), ("GET", "{}"), ("POST", ""), ("POST", "{}"), ("PUT", "{}"), ("PATCH", "{}"), ("DELETE", ""), ("DELETE", "{}"), ("OPTIONS", "")] {
            let (url, h) = serve("HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nX-A: b\r\nConnection: close\r\n\r\nno");
            let r = send(&Outgoing { method: m.into(), url, headers: vec![("X-T".into(), "1".into())], body: body.into() });
            let seen = h.join().unwrap();
            let r = r.unwrap_or_else(|e| panic!("{m} {body:?}: {e}"));
            assert_eq!((r.status, r.body.as_slice()), (404, &b"no"[..]));
            assert!(seen.starts_with(&format!("{m} /x ")) && seen.ends_with(body), "{seen}");
        }
    }
    #[test]
    fn redirect_is_shown_not_followed() {
        let (url, h) = serve("HTTP/1.1 302 Found\r\nLocation: http://example.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(send(&Outgoing { method: "GET".into(), url, headers: vec![], body: vec![] }).unwrap().status, 302);
        h.join().unwrap();
    }
    #[test]
    fn local_only() {
        assert!(is_local("https://localhost:7001/a") && is_local("http://127.0.0.1/"));
        assert!(!is_local("https://localhost.evil.com/") && !is_local("https://a@evil.com/localhost"));
    }
    #[test]
    fn refused_is_explained() {
        let e = send(&Outgoing { method: "GET".into(), url: "https://localhost:1/".into(), headers: vec![], body: vec![] }).unwrap_err();
        assert!(e.contains("Rider"), "{e}");
    }
}
