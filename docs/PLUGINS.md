# Complementos

Un complemento es un programa externo que añade cosas a las sesiones de ALarviTerm: una etiqueta, un cronómetro y acciones propias. Sirve para conectar la aplicación con herramientas de cada cual, como un control de horas o un gestor de tareas, sin que su código tenga que vivir en este repositorio.

![Dos sesiones con el complemento de ejemplo](captura-complementos.png)

ALarviTerm no hace ninguna conexión de red. Si un complemento habla con un servicio, lo hace él, con sus propias credenciales, y la aplicación nunca las ve.

## Instalar uno

Cada complemento es una carpeta dentro de `~/.config/alarviterm/plugins`. Para probar el de ejemplo, un cronómetro local por sesión:

```sh
mkdir -p ~/.config/alarviterm/plugins
cp -r examples/plugins/cronometro ~/.config/alarviterm/plugins/
```

Los complementos se leen al arrancar, así que hay que reiniciar ALarviTerm. Para quitar uno, borra su carpeta. La variable `ALARVITERM_PLUGINS_DIR` cambia la carpeta donde se buscan.

Un complemento se ejecuta con tus permisos. Instala solo los que hayas leído o en los que confíes.

## Dónde aparece

* En la fila de cada sesión de la barra lateral: la etiqueta, los botones de las acciones que lo pidan y el cronómetro.
* En el menú contextual de la sesión: todas las acciones.
* En la paleta de comandos: las acciones de la sesión actual.

## El manifiesto

`plugin.json`, en la carpeta del complemento:

```json
{
  "name": "Cronómetro",
  "command": ["./cronometro.py"],
  "interval": 30,
  "timeout": 5
}
```

| Campo | Significado |
| --- | --- |
| `name` | Nombre que ve el usuario. Si falta se usa el de la carpeta. |
| `command` | Programa y argumentos fijos. Un texto o una lista. Una ruta relativa se busca en la carpeta del complemento y un nombre suelto en el `PATH`. Obligatorio. |
| `interval` | Segundos entre dos consultas de estado. Por defecto 30, mínimo 5. |
| `timeout` | Segundos que se espera una respuesta. Por defecto 10, máximo 60. |

## El contrato

La aplicación ejecuta el programa en la carpeta del complemento, le escribe un JSON por la entrada estándar y lee otro de su salida. La salida de error se descarta. Todos los campos de las respuestas son opcionales.

### Estado

```
<command> status
```

Entrada:

```json
{
  "version": 1,
  "sessions": [
    {
      "id": "65d15c75894a",
      "name": "API pagos",
      "cwd": "/home/demo/proyectos/api",
      "kind": "claude",
      "group": "Trabajo",
      "project": null,
      "alive": true,
      "conversation": "0c5f3fec-42d6-486d-a108-46b0cefa5871"
    }
  ]
}
```

`kind` es `claude` o `shell`. `group` y `project` son nombres, o `null`. `conversation` es el identificador de la conversación de Claude Code que lleva la sesión, o `null` si aún no se conoce.

Salida:

```json
{
  "sessions": {
    "65d15c75894a": {
      "badge": "PAG 12",
      "tone": "ok",
      "timer_since": 1795302059,
      "tooltip": "Tarea en marcha",
      "actions": [
        { "id": "parar", "label": "Parar la tarea", "icon": "media-playback-stop-symbolic", "button": true },
        { "id": "ver", "label": "Abrir la tarea en la web" }
      ],
      "panel": {
        "title": "Pendientes",
        "items": [
          { "text": "Revisar el despliegue", "done": false },
          { "text": "Subir la rama", "done": true }
        ]
      }
    }
  },
  "error": null
}
```

| Campo | Significado |
| --- | --- |
| `badge` | Etiqueta corta junto al nombre de la sesión. |
| `tone` | Color de la etiqueta: `ok` verde, `warn` ámbar, `danger` rojo, `info` azul o `muted` apagado. |
| `timer_since` | Segundos Unix desde los que corre un cronómetro. La aplicación lo hace avanzar sola, sin volver a preguntar. |
| `order` | Número entero que ordena la sesión dentro de su grupo: las de número menor van antes y las que no lo dan, al final. Las sesiones encendidas siguen yendo por delante de las apagadas, y a igualdad se respeta el orden elegido en los ajustes. |
| `tooltip` | Texto de ayuda de la etiqueta y del cronómetro. |
| `actions` | Acciones para esa sesión. Como mucho 12. |
| `panel` | Lista que se enseña en la columna derecha cuando la sesión está a la vista. Lleva un `title` y hasta 200 `items`. |
| `error` | Problema que contar al usuario, por ejemplo que no hay red. Se avisa una vez mientras no cambie. |

De cada acción:

| Campo | Significado |
| --- | --- |
| `id` | Identificador. Letras sin tilde, números, guion y guion bajo, hasta 48 caracteres. Obligatorio. |
| `label` | Texto del menú y de la ayuda del botón. Obligatorio. |
| `icon` | Nombre de un icono simbólico del tema, como `media-playback-start-symbolic`, o un fichero `.svg` o `.png` de la carpeta del complemento, como `logo.svg`. El fichero se enseña con sus propios colores. |
| `button` | Con `true` la acción tiene además un botón en la fila de la sesión. Sin icono, el botón lleva el texto. |
| `tone` | Color del botón, con los mismos valores que la etiqueta. No afecta a un icono de fichero. |
| `text` | Texto corto, de hasta 24 letras, que el botón enseña en lugar del icono. Sirve para un dato que cambia, como un estado, y `label` queda como su ayuda. Se pinta en mayúsculas, como una etiqueta con el fondo del color de `tone`. |
| `slot` | Nombre de la columna del botón. Dos acciones que nunca salen a la vez, como empezar y parar, comparten columna dando el mismo nombre. Sin él, cada acción tiene la suya. |

Los datos de los complementos van en columnas: en todas las filas cada botón, el cronómetro y la etiqueta caen en el mismo sitio, y la sesión que no tiene alguno deja el hueco. Las columnas siguen el orden de los complementos y, dentro de cada uno, botones, cronómetro y etiqueta.

De cada elemento de `panel`:

| Campo | Significado |
| --- | --- |
| `text` | Texto del elemento, hasta 400 caracteres. Obligatorio. |
| `done` | Con `true` o `false` el elemento es una casilla, hecha o pendiente, y cuenta para la barra de progreso. Sin él es una línea de texto. |

La columna es de solo lectura. Lo pendiente se enseña antes que lo hecho. El ejemplo de `examples/plugins/pendientes` la rellena con las casillas del `TODO.md` de la carpeta de cada sesión.

Las sesiones que no aparecen en la respuesta se quedan sin nada. Si el programa falla o tarda demasiado, la aplicación conserva lo último que dijo y avisa.

### Acción

```
<command> action <id>
```

Entrada:

```json
{ "version": 1, "session": { "id": "65d15c75894a", "name": "API pagos", "cwd": "/home/demo/proyectos/api", "kind": "claude", "group": "Trabajo", "project": null, "alive": true } }
```

Salida:

```json
{ "ok": true, "message": "Tarea parada.", "open_url": "https://example.org/tareas/12" }
```

| Campo | Significado |
| --- | --- |
| `ok` | Si la acción salió bien. |
| `message` | Texto que se muestra un momento al pie de la ventana. |
| `open_url` | Dirección que abrir en el navegador. Solo se aceptan `http` y `https`. |
| `menu` | Lista de opciones, cada una con `id` y `label`, para cuando la acción necesita que el usuario elija. La aplicación las enseña en un menú junto a la sesión y la elegida se ejecuta como otra acción, con ese `id`, sobre la misma sesión. |

Un ejemplo de respuesta con menú, para cambiar el estado de una tarea:

```json
{ "ok": true, "menu": [ { "id": "mover-2", "label": "Pasar a En curso" }, { "id": "mover-3", "label": "Pasar a Hecho" } ] }
```

Después de cada acción la aplicación vuelve a pedir el estado, así que los botones y el cronómetro se actualizan al momento.

## Consejos

* La consulta de estado se repite cada pocos segundos. Si el dato viene de un servicio, guarda la última respuesta un rato en vez de pedirla cada vez.
* No escribas nada más que el JSON en la salida estándar.
* Guarda tus credenciales fuera de la carpeta del complemento y con permisos solo para ti.
* El ejemplo de `examples/plugins/cronometro` cabe en una pantalla y cubre las dos órdenes.

## Y un servidor MCP

Un servidor MCP da herramientas al modelo dentro de una conversación. Un complemento da botones a la persona en la ventana. Son cosas distintas y se pueden combinar: las sesiones de ALarviTerm usan tu configuración de Claude Code tal cual, con los servidores MCP que tengas en ella.
