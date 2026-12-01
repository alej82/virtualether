## Context

Proyecto nuevo, sin código previo. El entorno de desarrollo es Linux (Manjaro,
PipeWire 1.6.9) dentro de un contenedor que ve el socket nativo
`/run/user/1000/pipewire-0` y el socket de PulseAudio, con toolchain Rust
disponible. Las estaciones se comunicarán sobre una VPN tipo Tailscale/ZeroTier,
cuyo MTU por defecto es 1280 bytes y que ya aporta cifrado y direccionamiento
estable.

Ver `proposal.md` para la motivación y `specs/` para los contratos de
comportamiento.

## Goals / Non-Goals

**Goals:**

- Un binario único con subcomandos que levante servidor y estaciones sin pasos
  manuales de audio.
- Audio PCM transparente para modems, con latencia estable y sin drift a lo
  largo de un QSO.
- Colisiones honestas: dos señales simultáneas deben interferir como en el aire,
  no sumarse coherentemente.
- Canales independientes y autenticación simple por token.

**Non-Goals:**

- Propagación RF, multipathing, Doppler, AGC de receptor o IMD de transmisor.
- Cifrado de aplicación (la VPN ya cifra el transporte).
- NAT traversal, Windows/macOS, o soporte de audio sin PipeWire/PulseAudio.
- Simulación muestra-exacta de un transmisor o receptor real.
- Reproducción de voz de baja latencia estilo telefonía: el objetivo es el
  banco de pruebas de modems.

## Decisions

### Workspace Rust y separación de responsabilidades

Cuatro crates: `ether-proto` (tipos y codec del protocolo), `ether-server`
(buses de canal y mezcla), `ether-client` (puente de audio y sesión) y
`ether-cli` (parseo de argumentos y configuración).

- **tokio** para sockets y temporizadores.
- **Hilos dedicados + ring buffers** para el camino de audio. El callback de
  audio nunca corre dentro del runtime async: un bloqueo del scheduler produce
  glitches y jitter.
- **clap**, **serde/toml**, **tracing**, **hound**, **pipewire** + **rtrb** para el backend nativo, y un resampler de
  interpolación propio.

Alternativa descartada: un solo crate monolítico. Dificulta testear el protocolo
sin levantar audio.

### Protocolo binario propio sobre UDP

Cabecera fija little-endian con versión, tipo de mensaje, canal, estación,
secuencia y timestamp de muestra; payload PCM s16 mono 48 kHz de 10 ms (960
bytes). Mensajes de control separados (`JOIN`, `LEAVE`, `KEEPALIVE`, `STATUS`,
`ROSTER`). Token comparado en tiempo constante.

- 10 ms mantiene el datagrama por debajo de 1280 bytes con VPN.
- El timestamp de muestra permite reordenar y alinear sin depender del reloj de
  pared.

Alternativas descartadas: JSON o MessagePack (overhead y variabilidad de tamaño
en el camino caliente); RTP (más superficie de la necesaria y sin ventaja para
PCM crudo con un solo formato).

### El servidor es el reloj maestro

El servidor mantiene una timeline de muestras por canal. Cada estación trae su
propio reloj de audio; el cliente adapta su tasa contra la timeline del servidor
con un resampler de ratio variable e interpolación propia y ajusta su buffer de
jitter. Se evaluó `rubato`, pero la corrección necesaria es de pocos ppm y un
interpolador directo evita la latencia de bloque del resampler genérico.

- Sin esto, dos cristales con ±35 ppm se desalinean ~30 ms cada 10 minutos y el
  QSO se corta solo.
- El buffer de jitter se dimensiona en frames (por defecto 2–3) y se adapta si
  el llenado se sale de rango.

Alternativa descartada: dejar que PipeWire “lo arregle”. El grafo de PipeWire
corre al reloj de la tarjeta local, no al del servidor; el drift sigue existiendo.

### Mix-minus calculado en el servidor

Por cada oyente se resta su propia contribución del bus antes de enviarla. Un
flag de monitor entrega el bus completo.

- Evita que una estación se escuche con latencia y realimente.
- Permite que un tercer oyente experimente la colisión de A y B, que es el caso
  de prueba real.

Alternativa descartada: enviar el mix completo y silenciar localmente. Impide
cambiar a monitor sin coordinación y desperdicia ancho de banda.

### Modelo de canal en este orden

```
por fuente:  PCM → ganancia dB → retardo fraccional único → dither tenue
                                                                    │
bus:         Σ float32 → ruido del canal (dBFS) → soft-limit → s16 ─┘
```

- **Ganancia por transmisor**: reproduce niveles desiguales; en modos SSB la
  “captura” emerge del decodificador, no hace falta modelar FM.
- **Retardo fraccional + dither**: rompe la coherencia entre dos estaciones que
  envían la misma forma de onda. Sin esto, dos WSJT-X idénticos suman +6 dB y
  decodifican, lo que enseña una lección falsa.
- **Ruido después de la suma**: una sola realización por canal, compartida por
  los oyentes; suficiente para weak signal y más barato que ruido por oyente.
- **Soft-limit** en vez de clip duro: evita envolvente y mantiene la señal
  usable cuando hay pileup.

El retardo se implementa con un interpolador sinc/Lagrange corto; el dither es
ruido de muy bajo nivel. El offset de frecuencia (Hilbert) y la captura FM
quedan para una fase posterior.

### Detección de TX por energía con histéresis

RMS por frame con umbral de subida y umbral de bajada más tiempo de release
(por defecto ~300 ms). Alimenta roster, busy y métricas; no bloquea audio.

Alternativa descartada por ahora: PTT explícito. Requiere instrumentar la
aplicación o al usuario; se puede agregar como flag sin cambiar el modelo.

### Dispositivo virtual con backend abstracto

Un trait `AudioBackend` con dos implementaciones de producción:

1. **PipeWire nativo** (objetivo): un proceso registra un nodo `Audio/Sink` y un
   nodo `Audio/Source`, con buffers directos y control de quantum.
2. **PulseAudio** (fallback): sink nulo + monitor + `module-remap-source`, vía
   `libpulse` o `pactl`.

Para el primer hito se admite un backend de arranque basado en `pactl` +
`parec`/`pacat` detrás del mismo trait, de modo que el protocolo y la mezcla se
puedan validar antes de pelear con la API nativa.

- La limpieza se hace con `Drop` más manejadores de señal; al arrancar se
  detectan nodos residuales por prefijo de nombre.
- El dispositivo se presenta como 48 kHz mono s16; la conversión de otros
  formatos la hace el servidor de audio del sistema.

### Configuración y canales

Un único archivo TOML declara token, canales y parámetros del modelo. El
servidor construye un `HashMap<ChannelId, ChannelBus>`; cada bus tiene roster,
modelo propio y grabador opcional. Los canales no comparten estado de audio.

### Grabación

El grabador se engancha a la salida del bus (post-mezcla y post-modelo) en un
hilo dedicado y escribe WAV mono 48 kHz s16 con `hound`. Al detenerse o al
cerrar el servidor se finaliza la cabecera del archivo.

## Risks / Trade-offs

- **Drift de reloj residual** → resampler adaptativo con límite de corrección;
  si el buffer se sale de rango, resync audible pero acotado.
- **Latencia variable por DERP** → buffer de jitter configurable y métricas de
  pérdida/retardo por estación.
- **Colisiones artificialmente limpias** → decorrelación activa por defecto;
  test de regresión que compare suma con y sin decorrelación.
- **Fuga de nodos de audio** → limpieza por señal + barrido de prefijos al
  arrancar; test de creación/destrucción repetida.
- **Contenedor sin socket nativo** → fallback PulseAudio documentado y detección
  de backend en tiempo de ejecución.
- **Ancho de banda** → ~96 kB/s por estación en cada dirección; aceptable para
  pocas estaciones sobre VPN. La compresión queda fuera del MVP por
  transparencia.
- **Token en texto plano** → aceptable porque viaja dentro del túnel de la VPN;
  comparación en tiempo constante y rotación manual.
- **Umbral de energía mal calibrado** → valores por defecto conservadores y
  visibles en `status` para ajuste.

## Migration Plan

No hay migración: el repositorio está vacío. Entrega incremental por fases
(P0 a P3) según `tasks.md`; cada fase deja el binario utilizable. Rollback
trivial: no se modifica ningún sistema existente ni configuración global de
audio.
