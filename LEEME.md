# Recado

Cliente HTTP ligero en Rust. Guarda las peticiones en archivos `.http`, los mismos que usa Rider.

Para entender el código viniendo de C#, empieza por `APRENDER.md`.

## Instalar

    ./instalar.sh              usa el programa ya compilado
    ./instalar.sh --compilar   lo compila en tu equipo (necesita Rust)
    ./instalar.sh --quitar     lo desinstala

## Atajos

| Tecla | Acción |
|---|---|
| Ctrl + Enter | Enviar |
| Ctrl + S | Guardar |
| Ctrl + N | Nueva petición |
| Ctrl + L | Ir a la dirección |
| Ctrl + O | Cambiar de proyecto |

## Entornos y contraseñas

Junto a tus archivos `.http`, crea `http-client.env.json`:

    { "dev": { "email": "admin@unova.local" } }

Las contraseñas van en `http-client.private.env.json`:

    { "dev": { "password": "tu-contraseña" } }

Añade ese segundo archivo a `.gitignore`. Rider usa estos mismos archivos.

Si una variable está en varios sitios, manda primero la capturada de una respuesta, después el entorno y por último la del archivo.

## Guardar el token del login

En la pestaña Variables añade una captura, por ejemplo `token` con el campo `data.token`. En el archivo queda así:

    ### Iniciar sesión
    # @capture token = data.token
    POST {{baseUrl}}/api/login

Después usa `Authorization: Bearer {{token}}`. El valor solo vive en memoria: se borra al cerrar o al cambiar de entorno. Rider ve la línea como un comentario.

El botón «Token a todas» del panel izquierdo añade esa cabecera a todas las peticiones del proyecto, salvo a las que ya tienen `Authorization` (activada o no) y a la que captura `token`. Los archivos no cambian hasta que guardes.

## Límites de esta versión

- No sigue redirecciones: las muestra.
- No sube archivos (multipart) ni admite WebSocket o gRPC.
- No ejecuta los scripts de respuesta de Rider (`> {% %}`), pero los conserva.
- Acepta certificados sin validar solo en `localhost`. En cualquier otro servidor los comprueba.
