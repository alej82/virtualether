## 1. Andamiaje del workspace (P0)

- [x] 1.1 Crear el workspace Cargo con los crates `ether-proto`, `ether-server`, `ether-client` y `ether-cli`
- [x] 1.2 Declarar dependencias base (`tokio`, `clap`, `serde`, `toml`, `tracing`, `anyhow`, `thiserror`) y configuración de lints
- [x] 1.3 Configurar `tracing` con niveles y salida a stderr en todos los binarios
- [x] 1.4 Verificar `cargo fmt --check`, `cargo clippy` y `cargo test` como chequeo local

## 2. Protocolo (ether-proto)

- [x] 2.1 Definir la cabecera binaria: versión, tipo, canal, estación, secuencia y timestamp de muestra
- [x] 2.2 Implementar encode/decode con tests de ida y vuelta
- [x] 2.3 Validar longitud, MTU de 1280 bytes y rechazo de datagramas malformados
- [x] 2.4 Implementar los mensajes `JOIN`, `LEAVE`, `KEEPALIVE`, `STATUS` y `ROSTER`
- [x] 2.5 Cubrir con tests las versiones incompatibles y los frames fuera de orden
- [x] 2.6 Documentar el wire format en `docs/protocol.md`

## 3. Servidor: canales y mezcla (P0)

- [x] 3.1 Implementar la carga y validación de configuración TOML (token, canales, parámetros)
- [x] 3.2 Abrir el socket UDP y manejar el handshake `JOIN` con token en tiempo constante
- [x] 3.3 Mantener el roster por canal y difundir cambios a las estaciones
- [x] 3.4 Implementar un bus por canal con mezcla en float32 y soft-limit a s16
- [x] 3.5 Implementar mix-minus por oyente y el flag de monitor
- [x] 3.6 Implementar keepalive y expiración de estaciones inactivas
- [x] 3.7 Test de integración: dos clientes simulados, uno transmite y el otro recibe
- [x] 3.8 Test de aislamiento: el audio de un canal no aparece en otro

## 4. Cliente: sesión y puente de audio (P0)

- [x] 4.1 Implementar la sesión de cliente: join, keepalive, recepción, detección de caída y reconexión
- [x] 4.2 Definir el trait `AudioBackend` con operaciones de crear, leer, escribir y destruir
- [x] 4.3 Implementar el backend de arranque con `pactl` + `parec`/`pacat`
- [x] 4.4 Crear el sink y el source virtuales y puentearlos a la sesión
- [x] 4.5 Limpiar dispositivos con `Drop`, manejadores de señal y barrido de residuos al arrancar
- [x] 4.6 Imprimir al conectar los nombres del sink/source y el backend elegido
- [x] 4.7 Documentar y ejecutar la prueba manual: WSJT-X en A decodifica lo transmitido por B

## 5. CLI y configuración (P0)

- [x] 5.1 Implementar `clap` con los subcomandos `server`, `join`, `status` y `record`
- [x] 5.2 Validar los parámetros de `join` y listar canales disponibles ante un canal inexistente
- [x] 5.3 Implementar `status` con canales, estaciones, estado de TX y niveles
- [x] 5.4 Implementar `record` con inicio, parada por señal y finalización del WAV
- [x] 5.5 Asegurar códigos de salida correctos y diagnósticos por stderr
- [x] 5.6 Añadir tests de CLI con `assert_cmd`

## 6. Modelo de canal (P2)

- [x] 6.1 Aplicar ganancia configurable en dB por transmisor antes de la mezcla
- [x] 6.2 Añadir piso de ruido blanco configurable en dBFS por canal
- [x] 6.3 Implementar retardo fraccional único y dither por estación (decorrelación)
- [x] 6.4 Test de regresión: la misma señal enviada por dos estaciones no suma coherentemente con decorrelación activa
- [x] 6.5 Implementar detección de TX por RMS con umbral e histéresis
- [x] 6.6 Exponer el estado de canal ocupado como informativo, sin bloquear audio
- [x] 6.7 Grabar el bus post-mezcla a WAV mono 48 kHz s16
- [x] 6.8 Calcular y mostrar una estimación de nivel/SNR por estación en `status`

## 7. Reloj y jitter (P2)

- [x] 7.1 Implementar buffer de jitter por estación basado en timestamps de muestra
- [x] 7.2 Implementar resampleo adaptativo por interpolación contra la timeline del servidor
- [x] 7.3 Exponer métricas de llenado de buffer y corrección de tasa por estación
- [x] 7.4 Test de drift simulado con dos tasas de reloj distintas durante varios minutos

## 8. Backend PipeWire nativo (P2)

- [x] 8.1 Validar el crate `pipewire` y el ciclo de vida de nodos `Audio/Sink` y `Audio/Source`
- [x] 8.2 Implementar el backend nativo de PipeWire
- [x] 8.3 Seleccionar backend automáticamente con fallback a PulseAudio
- [x] 8.4 Test de creación y destrucción repetida sin nodos huérfanos

## 9. Endurecimiento y documentación (P3)

- [x] 9.1 Documentar topología sobre Tailscale/ZeroTier, MTU, puerto y firewall
- [x] 9.2 Publicar un `ether.toml` de ejemplo comentado
- [x] 9.3 Escribir el procedimiento de prueba con WSJT-X y fldigi
- [x] 9.4 Escribir guía de troubleshooting: drift, lazo de audio, backend y token
- [x] 9.5 Verificar el build `--release` y documentar requisitos de sistema

## 10. Extensiones futuras

Fuera del alcance de este cambio. Las cuatro extensiones (offset de frecuencia,
captura FM, PTT explícito y matriz de ganancia por oyente) quedaron registradas
en `docs/backlog.md`.
