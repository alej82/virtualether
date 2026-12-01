## Why

Probar modos digitales de radio (FT8, JS8, fldigi, Olivia) entre estaciones que
corren en máquinas distintas obliga hoy a mover la radio y la tarjeta de sonido,
a usar cables físicos, o a adaptar herramientas de audio-over-IP pensadas para
música (SonoBus, Jamulus, JackTrip) que no modelan un canal de radio ni ofrecen
un dispositivo virtual listo en un solo comando.

Un **éter virtual** — un bus de audio compartido por red, con semántica de canal
y colisiones realistas — convierte varias máquinas en un banco de pruebas
reproducible de modems: una estación transmite, otra escucha, y una tercera
puede verificar qué pasa cuando dos señales se pisan.

## What Changes

- **Servidor UDP** en Rust que mantiene uno o más canales independientes; cada
  canal mezcla el audio de las estaciones conectadas y lo distribuye.
- **Protocolo binario** de audio en PCM crudo s16 mono 48 kHz, con frames de
  10 ms (seguros para el MTU de 1280 de Tailscale), timestamps por estación y
  mensajes de control (join/leave/keepalive/status).
- **Autenticación por token** compartido en el handshake.
- **Modelo de canal realista**: ganancia por transmisor, piso de ruido
  configurable y decorrelación (delay fraccional + dither independiente) para
  que dos señales simultáneas interfieran de verdad en vez de sumarse
  coherentemente.
- **Mix-minus** por oyente: cada estación recibe el bus menos su propia
  contribución; un modo monitor opcional entrega el bus completo.
- **Detección de transmisión** por energía con umbral, para roster, estado de
  canal ocupado y aplicación de ganancias.
- **Dispositivo virtual** creado por un comando en Linux (PipeWire nativo con
  fallback PulseAudio): un sink donde la aplicación escribe y un source del que
  lee, puenteados al canal.
- **CLI** con subcomandos `server`, `join`, `status` y `record`, más archivo de
  configuración TOML por canal.
- **Grabación** del bus de un canal a WAV para depurar QSOs y decodificaciones.

## Capabilities

### New Capabilities

- `audio-ether-protocol`: handshake autenticado, encuadre de audio PCM,
  timestamps, keepalive y control entre clientes y servidor.
- `channel-mixer`: canales múltiples, mezcla float32, mix-minus, ganancia por
  transmisor, ruido, decorrelación, detección de TX y grabación del bus.
- `virtual-audio-device`: creación, exposición y destrucción ordenada del par
  sink/source virtual y su puente hacia el canal.
- `ether-cli`: comandos, configuración TOML, descubrimiento de canales y
  reporte de estado.

### Modified Capabilities

Ninguna: proyecto nuevo, sin specs existentes.

## Impact

- **Código nuevo**: workspace Rust (`ether-server`, `ether-client`, `ether-proto`,
  `ether-cli`) en este repositorio.
- **Dependencias de sistema**: `libpipewire-0.3` y `libpulse` (ambas ya presentes
  en el entorno de desarrollo); no requiere root ni módulos de kernel.
- **Plataforma**: solo Linux de escritorio con PipeWire o PulseAudio.
- **Red**: pensado para ejecutarse sobre una VPN tipo Tailscale/ZeroTier, que
  aporta direccionamiento estable y cifrado de transporte; no se implementa NAT
  traversal.
- **No afecta** ningún proyecto existente.
