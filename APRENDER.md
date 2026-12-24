# Entender Recado viniendo de C#

## Orden de lectura

1. `src/vars.rs`: variables. Al principio trae el vocabulario básico de Rust.
2. `src/client.rs`: envío de la petición.
3. `src/curl.rs`: importar y exportar curl.
4. `src/http_file.rs`: leer y guardar los `.http`. El más delicado.
5. `src/theme.rs`: colores y fuentes.
6. `src/main.rs`: la ventana. Al principio trae un mapa.

## Rust y C#

| Rust | C# |
|---|---|
| `struct` + `impl` | clase con sus métodos |
| `trait` / `impl X for Y` | interfaz / implementarla |
| `Option<T>` | `T?` |
| `Result<T, E>` y `?` | excepciones |
| `Vec<T>`, `HashMap<K, V>` | `List<T>`, `Dictionary<K, V>` |
| `match` | `switch` |
| `.map().filter().collect()` | `.Select().Where().ToList()` |
| `#[derive(...)]` | lo que un `record` genera solo |
| `mod` / `use` | archivos del proyecto / `using` |
| `Cargo.toml` | `.csproj` |

## La idea nueva: quién es el dueño de cada dato

- Cada dato tiene un único dueño. Al pasarlo a otra función, cambia de dueño y ya no puedes usarlo.
- Si solo quieres dejarlo ver, lo prestas con `&`. Para que lo modifiquen, con `&mut`.
- Puede haber muchos préstamos `&` a la vez, o uno solo `&mut`. Nunca las dos cosas.
- Si el compilador se queja y no ves cómo arreglarlo, `.clone()` hace una copia. En una app como esta no pasa nada por usarlo.

## Comandos

    cargo run              compila y abre la app
    cargo check            solo busca errores, mucho más rápido
    cargo test             ejecuta los tests
    ./instalar.sh --compilar   instala tu versión

La primera compilación descarga y compila las bibliotecas, así que tarda más.

## Ejercicios, de menos a más

1. **Un texto.** En `main.rs`, cambia el botón `"Nueva"` por `"Añadir"`. Ejecuta `cargo run`.
2. **Un número.** En `client.rs`, baja la espera máxima de 120 a 30 segundos.
3. **Un error a propósito.** En `http_file.rs`, añade `"TRACE"` a `METHODS` sin tocar el `7`. Lee lo que dice `cargo check` y corrígelo.
4. **Una función nueva.** En `vars.rs`, dentro de `dynamic`, añade antes de `_ => None`:

       "$hola" => Some("Hola".to_string()),

   Escribe `{{$hola}}` en el cuerpo de una petición. Después añade su comprobación al test `resolves`:

       assert_eq!(resolve("{{$hola}}", &v).0, "Hola");

5. **Un atajo.** En `main.rs`, busca `let key` y haz que Ctrl + R relea los archivos con `self.refresh()`.

Antes de cada cambio haz un commit: si algo se tuerce, `git restore .` te devuelve al punto anterior.
