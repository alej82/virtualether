# ether-cli Specification

## Purpose
Define la interfaz de línea de comandos y la configuración del éter: cómo se
levanta un servidor, cómo se une una estación, cómo se consulta el estado y cómo
se graba un canal, con errores legibles y códigos de salida utilizables en
scripts.
## Requirements
### Requirement: Subcomandos

La herramienta SHALL exponer los subcomandos `server`, `join`, `status` y
`record`, cada uno con ayuda propia accesible mediante `--help`, y SHALL
mostrar la lista de subcomandos cuando se invoca sin argumentos.

#### Scenario: Ayuda general

- **WHEN** el usuario ejecuta la herramienta sin argumentos o con `--help`
- **THEN** se listan los subcomandos disponibles con una descripción breve

#### Scenario: Ayuda de subcomando

- **WHEN** el usuario ejecuta `join --help`
- **THEN** se documentan las opciones de `join`, sus valores por defecto y las
  obligatorias

### Requirement: Configuración TOML validada

El servidor SHALL leer su configuración de un archivo TOML que declare token,
canales y parámetros del modelo de canal. La configuración SHALL validarse
antes de abrir el socket y los errores SHALL indicar el campo y el problema.

#### Scenario: Configuración válida

- **WHEN** el servidor arranca con un archivo TOML válido
- **THEN** abre el socket y registra los canales configurados

#### Scenario: Token ausente

- **WHEN** el archivo de configuración no define token
- **THEN** el servidor no arranca y reporta el campo faltante

#### Scenario: Canal duplicado

- **WHEN** el archivo define dos canales con el mismo nombre
- **THEN** el servidor no arranca y reporta el conflicto

### Requirement: Conexión de una estación

El subcomando `join` SHALL requerir servidor y nombre de estación, SHALL aceptar
un canal y un nombre de dispositivo, y SHALL imprimir al arrancar los nombres
del sink y del source creados junto con el backend de audio utilizado.

#### Scenario: Join con parámetros mínimos

- **WHEN** el usuario ejecuta `join` con servidor y nombre de estación
- **THEN** la estación se conecta al canal por defecto y muestra los nombres de
  sus dispositivos

#### Scenario: Canal inexistente

- **WHEN** el usuario pide un canal que el servidor no tiene
- **THEN** el comando falla con un mensaje que lista los canales disponibles

### Requirement: Estado del éter

El subcomando `status` SHALL mostrar, para el servidor consultado, los canales
existentes, las estaciones conectadas, su estado de transmisión y una estimación
de nivel o relación señal-ruido cuando esté disponible.

#### Scenario: Estado con estaciones activas

- **WHEN** el usuario consulta el estado de un servidor con estaciones
  conectadas
- **THEN** la salida lista cada canal con sus estaciones, estado de TX y nivel

#### Scenario: Servidor inaccesible

- **WHEN** el usuario consulta el estado de un servidor que no responde
- **THEN** el comando informa el fallo y termina con código distinto de cero

### Requirement: Grabación de un canal

El subcomando `record` SHALL iniciar la grabación de un canal indicado y
SHALL escribir un archivo WAV en la ruta pedida, finalizándolo al detenerse con
una señal de interrupción.

#### Scenario: Grabación iniciada y detenida

- **WHEN** el usuario ejecuta `record` sobre un canal y luego lo interrumpe
- **THEN** el archivo WAV indicado existe, es reproducible y contiene el audio
  del canal

#### Scenario: Ruta no escribible

- **WHEN** la ruta de salida no se puede escribir
- **THEN** el comando falla antes de iniciar la grabación con un mensaje claro

### Requirement: Códigos de salida y errores

La herramienta SHALL terminar con código 0 en éxito y con un código distinto de
cero ante cualquier error, y SHALL escribir los diagnósticos en stderr sin
mezclarlos con la salida normal.

#### Scenario: Error de configuración

- **WHEN** un subcomando falla por configuración inválida
- **THEN** el mensaje aparece en stderr y el código de salida no es 0

#### Scenario: Ejecución exitosa

- **WHEN** un subcomando completa su tarea correctamente
- **THEN** termina con código 0

