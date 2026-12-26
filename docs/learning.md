# Guía de aprendizaje — Rust para el dueño de Rustycorder

Este documento es para ti (dueño del proyecto), no para los agentes. No necesitas escribir el código: necesitas
poder **leer, probar, preguntar y decidir**. Los agentes harán el trabajo pesado, pero si entiendes diez
conceptos y revisas con una checklist, el proyecto se mantiene sano.

## 1. Ruta de estudio (en orden, sin prisa)

1. **The Rust Book** (https://doc.rust-lang.org/book/) — capítulos 1–10 y 13, 16, 17. Es la base; los capítulos
   4 (ownership) y 10 (genéricos/traits/lifetimes) son los que más vas a ver en el código.
2. **Rustlings** (https://rustlings.rust-lang.org/) — ejercicios cortos; hazlos en paralelo a los capítulos.
3. **Rust by Example** (https://doc.rust-lang.org/rust-by-example/) — consulta rápida con ejemplos.
4. **Comprehensive Rust** (https://google.github.io/comprehensive-rust/) — repaso estructurado de un día.
5. **Crust of Rust** (YouTube, Jon Gjengset) — cuando quieras profundidad en threads, canales, `Arc`/`Mutex`.
6. **Effective Rust** (https://www.effective-rust.com/) — buen código y decisiones prácticas.
7. Más adelante: *Rust for Rustaceans*. Referencia puntual: The Rust Reference y el Rustonomicon (no los leas
   de corrido).

No necesitas aprender `async`/Tokio para este proyecto: **no lo usamos**. Hilos + canales + `std::process`
alcanzan y son más fáciles de leer.

## 2. Los 10 conceptos que sí importan aquí (y dónde los ves)

| Concepto | Idea en una frase | Dónde verlo en Rustycorder |
|---|---|---|
| Ownership / préstamos | Cada valor tiene un dueño; prestar (`&`) es dejar ver sin entregar | Por qué los agentes usan `Arc<…>` para compartir el servicio entre hilos |
| `Result` + `?` + `thiserror` | Los errores son valores; `?` propaga el error | Todo `rustycorder-core`, `store`, `media`; los errores de usuario nunca hacen panic |
| Traits | Un contrato que varios tipos implementan | `RecordingBackend` (FFmpeg real vs `LavfiTest` para pruebas), `HttpTransport` en el updater |
| Módulos, crates y workspace | Un crate es una unidad compilada; el workspace agrupa varios | `crates/rustycorder-*` y `apps/desktop`; reglas de dependencia en `docs/architecture.md` |
| Hilos + canales (`mpsc`) | Un hilo produce mensajes, otro los consume; sin memoria compartida | Supervisor de grabación → eventos al UI; hilos de audio → pipes |
| `Arc<Mutex<T>>` | Compartir datos entre hilos con candado; el candado se suelta pronto | Estado compartido en `AppService`; regla: nunca en el hilo de UI |
| `Send` / `Sync` | Compilador verifica que sea seguro mover/compartir datos entre hilos | Errores del compilador al pasar objetos al hilo del grabador |
| `serde` (Serialize/Deserialize) | Convertir structs a/desde JSON | EDL (`edits.edl_json`), presets, `manifest.json` de bundles |
| Iteradores y closures | Cadenas `.iter().map().filter().collect()` y funciones `\|x\| …` | Normalización de EDL, parseo de `-progress`, cálculo de rects |
| `unsafe` acotado | Desactivar garantías del compilador con justificación | Solo en `rustycorder-capture/src/win/`; el resto `forbid(unsafe_code)` |

Lifetimes (`'a`): basta con entender que un préstamo no puede vivir más que el dato al que apunta. Si un agente
escribe `struct Foo<'a> { … }`, pregunta qué está prestando y por qué no usa un `String` propio.

## 3. Cómo revisar un PR de un agente (checklist de 8 preguntas)

1. ¿La tarjeta de `PLAN.md` describe exactamente lo que el diff hace? ¿Se coló algo fuera de alcance?
2. ¿El diff toca una capa que no le toca? (UI no debe importar SQLite/ffmpeg; `core` no debe hacer I/O.)
3. ¿Agregó dependencias o `unsafe` sin ADR/aprobación? (Revisa `Cargo.lock`, `Cargo.toml`, `#[allow]`.)
4. ¿Hay `unwrap()`/`expect()` en código de librería? ¿Errores de usuario bien explicados?
5. ¿Hay trabajo pesado en el hilo de UI o un `sleep`/bucle en algún lado?
6. ¿Tiene la evidencia que pide `docs/testing.md`? (tests, `ffprobe`, `--snap`/`--tree`, números de bench).
7. ¿Se actualizó `PLAN.md` y la doc afectada? ¿El resumen “Para ti (Rust)” es claro?
8. ¿Puedo probarlo yo? Corre la app o el comando que indica el PR y verifica el resultado visible.

Si algo no cuadra: pide al agente que lo explique línea por línea **antes** de aceptar. “No lo entiendo” es una
pregunta válida. Los agentes pueden equivocarse: el compilador y los tests son buenos guardias, pero no saben si
la app es agradable de usar.

## 4. Glosario inglés → español

| Término | Significado |
|---|---|
| crate | Unidad de compilación/paquete de Rust (biblioteca o binario) |
| workspace | Conjunto de crates que se compilan juntos (nuestro repo) |
| sidecar | Programa externo que se distribuye junto a la app (`ffmpeg.exe`) |
| child process | Proceso hijo lanzado por la app (siempre dentro de un Job Object) |
| Job Object | Mecanismo de Windows que mata el proceso hijo si la app muere |
| mux / remux | Juntar pistas en un contenedor / cambiar de contenedor sin recodificar (`-c copy`) |
| segmento | Archivo MKV por tramo de grabación; pausar = cerrar uno y empezar otro |
| EDL | Edit Decision List: edición no destructiva (qué tramos se conservan, recortes…) |
| overlay | Ventana superpuesta (selector de región, HUD) o capa de cámara sobre el video |
| snapshot (`--snap`) | Captura PNG que genera Rune en modo headless para revisar la UI |
| tree (`--tree`) | Volcado del árbol de accesibilidad (nombres, roles, foco) |
| fixture | Datos de prueba sintéticos y pequeños |
| gate | Verificación obligatoria para dar una tarjeta por terminada |
| budget | Límite medible de rendimiento (CPU, RAM, latencia) |
| scope creep | Meter funciones no planificadas en una tarea |
| throttle | Limitar la frecuencia de eventos (p. ej. progreso 4 veces/s) |
| GDI / WGC / DXGI | APIs de Windows para capturar pantalla (GDI simple, WGC moderna, DXGI duplicación) |
| WASAPI | API de audio de Windows (micrófono y loopback del sonido del sistema) |
| loopback | Capturar el audio que sale por los altavoces |
| hardware encoder | Codificador en GPU (NVENC NVIDIA, AMF AMD, QSV Intel, MF Media Foundation) |

## 5. Hábitos que te van a servir

- **Pide explicaciones en español sencillo**: “explícame este archivo como si no supiera Rust” funciona.
- **Corre la app seguido**: el compilador no ve si un botón queda feo o si un flujo tarda 2 segundos.
- **Una tarjeta a la vez**: si un PR intenta hacer tres cosas, pide dividirlo.
- **Anota tus dudas fuera del repo** (cuaderno): las dudas repetidas se convierten en doc o en un test.
- **Confía en los tests, pero léelos**: un test que no puede fallar no prueba nada.
- **No toques la biblioteca real en pruebas**: usa una carpeta demo/temporal; lo real se prueba solo en el
  smoke manual (y con cuidado, porque tus capturas son privadas).

## 6. Primeros pasos cuando el repo exista

```powershell
. .\scripts\dev-env.ps1        # si abriste la terminal antes de instalar herramientas
rustup show                    # debe decir 1.101.0
just --list                    # recetas disponibles
just verify                    # puerta rápida (fmt, clippy, tests, deny, arch)
cargo run -p rustycorder       # abre la app (la primera compilación de Rune tarda)
just ui-snap                  # snapshot headless de una escena demo
```

Si algo falla, copia el error completo al agente y pídele que explique la causa antes de arreglarlo: ahí es
donde más se aprende.
