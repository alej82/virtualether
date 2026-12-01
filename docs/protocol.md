# Protocolo VirtualEther v1

Todos los mensajes viajan en un único datagrama UDP, en little-endian, y
comienzan con una cabecera de 8 bytes:

```
 0      2      3      4            6      7         8
 +------+------+------+------------+------+---------+
 | magic| ver  | tipo | sesión u16 | flags| reserv. |
 | 0x4554 (ET)  |      |            |      |         |
 +------+------+------+------------+------+---------+
```

- `magic` = `0x4554` (`"ET"`).
- `ver` = `1`.
- `tipo`: ver tabla.
- `sesión`: identificador asignado por el servidor (`0` cuando no aplica).
- `flags`: bit 0 = monitor, bit 1 = transmitiendo (solo en roster/status),
  bit 2 = canal ocupado (reservado).

Los mensajes que no son de audio terminan exactamente donde termina su cuerpo.
Un datagrama con bytes sobrantes o faltantes se descarta.

## Tipos de mensaje

| Valor | Tipo          | Dirección        | Cuerpo |
|-------|---------------|------------------|--------|
| 1     | `JOIN`        | cliente → server | canal, estación, token, formato |
| 2     | `JOIN_ACK`    | server → cliente | canal, sample rate, frame samples, flags |
| 3     | `JOIN_NACK`   | server → cliente | código, mensaje |
| 4     | `AUDIO`       | ambos            | seq, timestamp, 960 B PCM |
| 5     | `LEAVE`       | cliente → server | vacío |
| 6     | `KEEPALIVE`   | cliente → server | vacío |
| 7     | `STATUS_REQ`  | cliente → server | token |
| 8     | `STATUS_RESP` | server → cliente | canales y estaciones |
| 9     | `ROSTER`      | server → cliente | canal y estaciones |
| 10    | `ERROR`       | server → cliente | código, mensaje |

## Cadenas

Las cadenas se codifican con un byte de longitud seguido de UTF-8:

- canal y estación: máximo 32 bytes;
- token: máximo 64 bytes;
- mensajes de error: máximo 200 bytes.

## `JOIN`

```
canal:string  estación:string  token:string  sample_rate:u32  canales:u8  formato:u8
```

`formato = 0` significa PCM s16 little-endian. `sample_rate` debe ser 48000 y
`canales` debe ser 1. El flag `monitor` de la cabecera pide el bus completo en
lugar de mix-minus.

Códigos de rechazo:

| Código | Significado |
|--------|-------------|
| 1      | token inválido |
| 2      | canal inexistente |
| 3      | formato no soportado |

## `AUDIO`

```
seq:u32  timestamp:u64  payload[960] (480 muestras i16 little-endian)
```

- `timestamp` es la posición de la primera muestra en la timeline del emisor,
  en muestras desde el inicio de la sesión.
- `seq` es un contador monótono que permite descartar duplicados.
- El datagrama completo mide 980 bytes, por debajo del MTU de 1280 de
  Tailscale/WireGuard.

El servidor reordena por timestamp dentro de una ventana acotada y mantiene un
buffer de jitter por estación. Cada estación recibe un timestamp global del
servidor y un `seq` propio del stream de salida.

## `ROSTER` y `STATUS_RESP`

Una estación se codifica así:

```
nombre:string  sesión:u16  flags:u8  level:i16  snr:i16  buffer:i16  ppm:i16
```

- `level`: dBFS × 100; `i16::MIN` significa silencio.
- `snr`: dB × 100; `i16::MIN` significa no disponible.
- `buffer`: frames de audio en buffer × 100; `i16::MIN` = no disponible.
- `ppm`: corrección de resampleo en partes por millón; `i16::MIN` = no
  disponible.

`ROSTER` lleva el nombre del canal y la lista de estaciones. `STATUS_RESP`
lleva un `u16` con la cantidad de canales y, por cada canal, su nombre, un
`u16` con la cantidad de estaciones y las estaciones.

Las respuestas de estado se truncan para no superar 1280 bytes; con muchos
canales o estaciones, la lista puede quedar incompleta en un único datagrama.

## Comportamiento temporal

- Frames de 10 ms (480 muestras a 48 kHz).
- El servidor mezcla en un tick de 10 ms y envía un frame a cada oyente.
- El cliente envía audio cada 10 ms y un `KEEPALIVE` cada segundo.
- El servidor expira una estación tras `timeout_ms` sin paquetes
  (por defecto 5000 ms).
- La corrección de deriva usa un resampleo de ratio variable de hasta ±2000 ppm.
