# virtual-audio-device Specification

## Purpose
Define cómo una estación expone un dispositivo de audio virtual en Linux —un
sink donde las aplicaciones escriben y un source del que leen— y lo puentea de
forma transparente con su canal del éter.
## Requirements
### Requirement: Creación del par sink/source

El comando de conexión SHALL crear un sink virtual donde las aplicaciones
escriben audio y un source virtual del que las aplicaciones leen, ambos
visibles para los clientes de PipeWire y PulseAudio con nombres estables
derivados del nombre de estación.

#### Scenario: Dispositivo visible

- **WHEN** una estación se conecta al éter
- **THEN** el sink y el source aparecen en la lista de dispositivos del sistema
  con el nombre configurado

#### Scenario: Nombres por defecto

- **WHEN** no se especifica un nombre de dispositivo
- **THEN** se usan nombres por defecto documentados y estables entre reinicios

### Requirement: Puente bidireccional

El audio que las aplicaciones escriben en el sink SHALL enviarse al canal de la
estación, y el audio que el servidor entrega para esa estación SHALL estar
disponible para las aplicaciones que lean del source.

#### Scenario: Tono de ida y vuelta

- **WHEN** una aplicación escribe un tono en el sink de la estación A y la
  estación B está escuchando el mismo canal
- **THEN** el tono aparece en el source de la estación B

#### Scenario: Audio recibido disponible

- **WHEN** el servidor envía la mezcla del canal a una estación
- **THEN** una aplicación que graba del source de esa estación recibe ese audio

### Requirement: Formato de audio del dispositivo

El dispositivo SHALL operar a 48 kHz mono s16 y SHALL tolerar que las
aplicaciones usen otros formatos o frecuencias, dejando la conversión al
servidor de audio del sistema.

#### Scenario: Aplicación en otro formato

- **WHEN** una aplicación escribe audio a 44,1 kHz estéreo en el sink virtual
- **THEN** el puente entrega al éter audio correctamente convertido a 48 kHz
  mono

### Requirement: Limpieza al salir

Al terminar de forma ordenada —por señal, error o cierre del comando— la
estación SHALL eliminar el sink, el source y cualquier nodo o módulo auxiliar
creado, sin dejar dispositivos huérfanos.

#### Scenario: Salida con Ctrl-C

- **WHEN** el usuario interrumpe el comando de conexión
- **THEN** el sink y el source desaparecen de la lista de dispositivos

#### Scenario: Caída del proceso

- **WHEN** el proceso termina de forma abrupta
- **THEN** la siguiente ejecución detecta y limpia los nodos residuales antes de
  crear los nuevos

### Requirement: Sin privilegios de root

La creación y destrucción del dispositivo SHALL funcionar con la sesión de
audio del usuario, sin requerir root, módulos de kernel ni configuración del
sistema.

#### Scenario: Usuario sin privilegios

- **WHEN** un usuario normal ejecuta el comando de conexión en su sesión
  gráfica
- **THEN** el dispositivo se crea sin pedir contraseña ni modificar
  configuración global

### Requirement: Backend PipeWire con fallback PulseAudio

La implementación SHALL preferir la API nativa de PipeWire y SHALL funcionar
sobre PulseAudio cuando solo esté disponible el socket de compatibilidad,
informando qué backend se usó.

#### Scenario: Solo hay PulseAudio

- **WHEN** el sistema expone únicamente el socket de PulseAudio
- **THEN** el comando crea el dispositivo mediante ese backend y lo registra en
  su salida

#### Scenario: PipeWire disponible

- **WHEN** el sistema expone el socket nativo de PipeWire
- **THEN** el comando usa el backend nativo y lo informa

### Requirement: Servidor inaccesible

Si el servidor no responde al conectar o se pierde durante la sesión, el
dispositivo SHALL seguir existiendo y entregando silencio, y el comando SHALL
registrar el problema y reintentar la conexión sin destruir el dispositivo.

#### Scenario: Servidor caído al iniciar

- **WHEN** la estación arranca y el servidor no responde
- **THEN** el dispositivo queda creado, se emite silencio y se reintenta el
  join periódicamente

#### Scenario: Corte durante la sesión

- **WHEN** se pierde la conexión con el servidor en medio de una sesión
- **THEN** el comando registra el corte, mantiene el dispositivo y reintenta

