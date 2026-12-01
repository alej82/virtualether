# channel-mixer Specification

## Purpose
Define el comportamiento del servidor como bus de audio compartido: canales
independientes, mezcla con mix-minus y un modelo de canal que hace que las
colisiones entre estaciones se comporten como en una radio real.
## Requirements
### Requirement: Canales independientes

El servidor SHALL mantener un bus de audio separado por cada canal configurado.
El audio recibido en un canal MUST NOT aparecer en ningún otro canal.

#### Scenario: Aislamiento entre canales

- **WHEN** una estación transmite en el canal `20m` mientras otra escucha en
  `40m`
- **THEN** la estación de `40m` recibe silencio de esa transmisión

### Requirement: Mezcla con headroom

El servidor SHALL sumar las contribuciones en coma flotante y SHALL limitar o
recortar el resultado antes de convertirlo a s16, de modo que la suma de dos
señales a escala completa no produzca desbordamiento circular.

#### Scenario: Dos señales a escala completa

- **WHEN** dos estaciones transmiten simultáneamente a nivel máximo
- **THEN** el bus resultante queda limitado sin envolvente ni inversión de signo

### Requirement: Mix-minus por oyente

Cada estación SHALL recibir el bus del canal menos su propia contribución. Una
estación MUST NOT escuchar su propio audio en la salida del canal salvo que
haya pedido el modo monitor.

#### Scenario: Estación no se escucha

- **WHEN** una estación transmite y recibe el bus del canal
- **THEN** su propia señal no aparece en el audio recibido

#### Scenario: Modo monitor

- **WHEN** una estación activa el flag de monitor
- **THEN** recibe el bus completo, incluida su propia contribución

### Requirement: Ganancia por transmisor

El servidor SHALL aplicar una ganancia configurable en dB a la contribución de
cada estación antes de mezclarla. La ganancia SHALL ser única por estación y
aplicarse igual para todos los oyentes del canal.

#### Scenario: Atenuación de una estación

- **WHEN** una estación tiene configurada una ganancia de −6 dB
- **THEN** su contribución aparece a la mitad de amplitud en el bus

#### Scenario: Estación más fuerte captura el canal

- **WHEN** dos estaciones transmiten en el mismo tono con 10 dB de diferencia
- **THEN** el oyente recibe una mezcla donde la señal fuerte domina

### Requirement: Piso de ruido configurable

El servidor SHALL poder añadir ruido blanco al bus de un canal a un nivel
configurable en dBFS. Con el ruido desactivado, un canal sin transmisiones SHALL
producir silencio digital.

#### Scenario: Ruido desactivado

- **WHEN** el piso de ruido está en −∞ y nadie transmite
- **THEN** el bus contiene únicamente muestras en cero

#### Scenario: Ruido activo

- **WHEN** el piso de ruido está configurado a −80 dBFS
- **THEN** el nivel medido del bus sin transmisiones corresponde a −80 dBFS
  dentro de la tolerancia declarada

### Requirement: Decorrelación de colisiones

Cuando el realismo de colisiones está activo, el servidor SHALL aplicar a la
contribución de cada estación un retardo fraccional y un dither independientes,
de modo que dos estaciones que envían la misma forma de onda no queden alineadas
muestra a muestra.

#### Scenario: Señales idénticas no suman coherentemente

- **WHEN** dos estaciones envían la misma forma de onda en el mismo instante con
  decorrelación activa
- **THEN** la suma registrada difiere de la suma coherente de +6 dB

#### Scenario: Decorrelación desactivada

- **WHEN** la decorrelación está desactivada y dos estaciones envían la misma
  forma de onda alineada
- **THEN** la suma coincide con la suma muestra a muestra de ambas señales

### Requirement: Detección de transmisión por energía

El servidor SHALL clasificar a una estación como transmisora cuando la energía
RMS de sus frames supere un umbral configurable, aplicando histéresis para
evitar parpadeo, y SHALL reflejar ese estado en el roster y en el indicador de
canal ocupado.

#### Scenario: Estación en silencio

- **WHEN** una estación envía frames por debajo del umbral
- **THEN** el roster la muestra como inactiva

#### Scenario: Inicio de transmisión

- **WHEN** una estación supera el umbral de energía
- **THEN** el roster la muestra como transmisora y el canal como ocupado

### Requirement: Estado de canal ocupado informativo

El estado de canal ocupado SHALL ser informativo. El servidor MUST NOT bloquear
la mezcla ni el envío de audio de una estación por estar el canal ocupado.

#### Scenario: Dos transmisiones simultáneas

- **WHEN** dos estaciones transmiten a la vez en el mismo canal
- **THEN** el servidor mezcla ambas y marca el canal como ocupado, sin rechazar
  ninguna transmisión

### Requirement: Grabación del bus

El servidor SHALL poder grabar el bus de un canal, después de la mezcla y el
modelo de canal, a un archivo WAV mono 48 kHz s16. La grabación SHALL
finalizarse correctamente al detenerse o al cerrarse el servidor.

#### Scenario: Grabación de un QSO

- **WHEN** se inicia la grabación del canal `20m` y dos estaciones intercambian
  audio
- **THEN** el archivo WAV resultante contiene la mezcla del canal y puede
  reproducirse con herramientas estándar

