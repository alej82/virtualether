# audio-ether-protocol Specification

## Purpose
Define el contrato de red entre estaciones y servidor: handshake autenticado,
encuadre de audio PCM con timestamps, keepalive y mensajes de control por canal.
Es la capa que permite que clientes de distintas versiones intercambien audio de
forma interoperable y verificable sobre UDP.
## Requirements
### Requirement: Handshake de sesión

Cada estación SHALL iniciar la sesión con un mensaje `JOIN` que declare canal,
nombre de estación, token y formato de audio. El servidor SHALL aceptar el join
solo si el token es válido y el canal existe, y SHALL responder con un
identificador de sesión y los parámetros efectivos del canal.

#### Scenario: Join aceptado

- **WHEN** una estación envía `JOIN` con token válido y un canal existente
- **THEN** el servidor responde con un identificador de sesión y los parámetros
  del canal

#### Scenario: Join con token inválido

- **WHEN** una estación envía `JOIN` con un token que no coincide
- **THEN** el servidor rechaza la sesión con un motivo explícito y no crea
  estado de estación

#### Scenario: Join a un canal inexistente

- **WHEN** una estación envía `JOIN` a un canal que no está configurado
- **THEN** el servidor rechaza la sesión e informa el nombre del canal pedido

### Requirement: Encuadre de audio

Cada frame de audio SHALL transportar 10 ms de PCM s16 mono a 48 kHz (960
bytes de payload) precedidos por una cabecera con identificador de estación,
número de secuencia y timestamp de muestra. Ningún datagrama SHALL superar los
1280 bytes para evitar fragmentación sobre Tailscale.

#### Scenario: Frame dentro del MTU

- **WHEN** una estación envía un frame de 10 ms con su cabecera
- **THEN** el datagrama completo mide como máximo 1280 bytes

#### Scenario: Frame malformado

- **WHEN** el servidor recibe un datagrama con longitud o cabecera inválidas
- **THEN** lo descarta sin afectar la sesión de la estación

### Requirement: Orden y descarte por timestamp

El receptor SHALL reordenar los frames dentro de una ventana de jitter acotada
usando el timestamp de muestra, y SHALL descartar frames duplicados o que
lleguen después de que su posición ya fue reproducida.

#### Scenario: Frames fuera de orden

- **WHEN** dos frames de la misma estación llegan invertidos dentro de la
  ventana de jitter
- **THEN** el receptor los reproduce en el orden correcto

#### Scenario: Frame tardío

- **WHEN** un frame llega después de que su posición temporal ya fue consumida
- **THEN** el receptor lo descarta y continúa sin cortar el audio

### Requirement: Keepalive y expiración de estación

La estación SHALL enviar keepalives periódicos cuando no hay audio. El servidor
SHALL eliminar del roster a una estación tras un número configurable de
intervalos sin paquetes, y la estación SHALL detectar la pérdida del servidor y
reintentar la conexión.

#### Scenario: Estación silenciosa expira

- **WHEN** una estación deja de enviar audio y keepalives durante el timeout
  configurado
- **THEN** el servidor la retira del roster y deja de mezclar su contribución

#### Scenario: Pérdida del servidor

- **WHEN** la estación deja de recibir respuestas del servidor
- **THEN** marca la sesión como caída y reintenta el `JOIN`

### Requirement: Mensajes de control

El protocolo SHALL incluir mensajes de `LEAVE`, consulta de estado/roster y un
flag de monitor por estación. El servidor SHALL notificar los cambios de roster
a las estaciones del mismo canal.

#### Scenario: Salida ordenada

- **WHEN** una estación envía `LEAVE`
- **THEN** el servidor la retira del roster y notifica a las demás estaciones

#### Scenario: Cambio de roster

- **WHEN** una estación se une o se retira de un canal
- **THEN** las estaciones restantes de ese canal reciben el roster actualizado

### Requirement: Versionado del protocolo

Todo mensaje SHALL declarar una versión de protocolo. El servidor SHALL rechazar
con un motivo legible las sesiones cuya versión no sea compatible.

#### Scenario: Versión incompatible

- **WHEN** una estación se conecta con una versión de protocolo no soportada
- **THEN** el servidor rechaza el join e informa la versión recibida y la
  esperada

