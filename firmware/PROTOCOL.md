# How the app and the board talk

Version 1. Text lines that end with `\n`, words and numbers with one space between them. `\r` is ignored.
You can watch everything in a serial monitor. The app shows the same lines in its log.

In the examples `>` goes to the board and `<` comes back. The two characters are not sent.

## Checksum

Every line ends with `*` and a checksum of everything before the `*`: CRC-16 with polynomial 0x1021 and
start value 0xFFFF, as four digits `0-9A-F`. The text `123456789` gives `29B1`. Data lines come often, so
they carry only the last two digits. Four things need no checksum: `!`, `.`, `?` and `y`.

A line with a wrong checksum, or longer than 95 characters, does nothing. The board answers `bad`.

## First contact

```
< boot*A227
> 0 hello*5E29
< hello 1 5000 -12 12 4 1000 115200 My machine*FA45
```

The board says `boot` when it starts. An app that opens a port should say hello once, at once, and then
stay silent until `boot` comes or 2.5 s have passed: the boot loader of a Mega waits for seconds after
every character it gets. `0 hello` stops whatever runs, puts all settings back to those of
the sketch, and forgets the controller. The answer holds:

| Field | Meaning |
|---|---|
| `1` | version of the protocol |
| `5000` | present sample time in µs |
| `-12 12` | widest limits of the actuator, from the sketch |
| `4` | how many filter sections fit |
| `1000` | shortest sample time in µs |
| `115200` | what the link can carry in baud, 0 for no limit |
| the rest | name of the board |

Before the first `0 hello` every order is refused with `no … hello`. This is how the app notices that a
board has started again. `?` gives the same answer as `0 hello` but changes nothing.

## Orders

An order is a number from 1 to 65535, a word and its numbers. The board answers with the same number:

```
> 1 rate 2000*0B33
< ok 1*42F2
> 2 limits -24 24*536C
< no 2 range*DC12
```

The app sends one order at a time, repeats it after 0.3 s without an answer or at once after `bad`, and
gives up after ten tries. If the board gets the number of the last accepted order again, it answers `ok`
without doing it twice. All orders except `ref` are refused with `busy` while a test runs.

Numbers may look like `12`, `-0.5` or `1.5e-7`. `1e30` stands for "no limit".

| Order | Numbers |
|---|---|
| `rate` | sample time in µs. A different one makes the board forget its controller |
| `limits` | lowest and highest value of the actuator |
| `safe` | range of the measurement outside of which the board switches off. Without numbers: no range |

Reasons for `no`: `hello`, `busy`, `range` (outside of what the sketch allows), `fast` (sample time),
`sections` (too many), `controller` (not complete), `what` (not understood).

### Controller

It comes in pieces, because a small board cannot take long lines. It runs only when all of them have
arrived. The names are those of `Recipe` in `crates/core/src/controller.rs`.

| Order | Numbers |
|---|---|
| `new` | number of sections, sample time in µs. Clears the old controller |
| `pi` | `kp ki_half b` |
| `d` | `d_keep d_gain c` |
| `pre` | `reference_keep ff_reference ff_velocity ff_acceleration` |
| `out` | `gain u_min u_max` |
| `wind` | `hold` (0 or 1) `back integral_sign` |
| `sec` | index from 0, `b0 b1 b2 a1 a2` |

One sample with reference `w` and measurement `y`:

```
r = reference_keep * r + (1 - reference_keep) * w
e = r - y
d = d_keep * d + d_gain * ((c * r - y) - (the same one sample before))
i = integral + ki_half * (e + e before)
v = kp * (b * r - y) + i + d
v = through all sections: out = b0 * v + s0;  s0 = b1 * v - a1 * out + s1;  s1 = b2 * v - a2 * out
v = gain * v + ff_reference * r + ff_velocity * (r - r before)
    + ff_acceleration * (r - 2 * r before + r two before)
u = v within the limits of the controller and of the board
integral = i + back * (u - v), but not if hold = 1 and (v - u) * e * integral_sign > 0
```

At the start all old values of `r` are the measurement, and `integral = kp * (1 - b) * y`, so that the
output begins at zero.

### Tests

Time is counted in slots. One slot is `every` samples long, and one data line is sent at its start. The
app chooses `every` so that the link can carry the data. `last` is the number of the last slot.

| Order | Numbers |
|---|---|
| `step` | `every last from to at`: actuator, changes in slot `at` |
| `prbs` | `every last bias size hold`: every `hold` slots a new bit chooses `bias + size` or `bias - size` |
| `chirp` | `every last bias size rate growth`: `bias + size * sin(2π x)`. In every slot `x` grows by `rate`, and then `rate` by `rate * growth` |
| `relay` | `every last bias size band`: `bias - size` when the measurement is more than `band` above its mean in slot 0, `bias + size` when it is as far below |
| `loop` | `every last from to at`: closed loop, reference changes in slot `at` |
| `follow` | `every reference`: closed loop without end |
| `ref` | `reference`: a new one while `follow` or `loop` runs |

In open loop the actuator stays at zero in slot 0, so that the data shows from where the machine started,
and it changes only at the start of a slot, so that the data shows everything the machine got. Only the
relay switches at every sample. The bits come from a shift register that starts at 0xACE1: the lowest bit
is the next one, then the register moves right, and if the bit was 1 it is combined with 0xB400 by
exclusive or.

## Data

```
> 7 step 1 400 0 5 100*E9F1
< ok 7*2234
< 0 0 0.024414 0*5A
< 5000 0 0.0292969 0*05
```

Time since the start in µs, reference (0 in open loop), measurement, actuator. The time is a multiple of
the sample time and starts over after 2³² µs. A missing line is a gap in the time.

While nothing runs, `y` on a line of its own asks for the measurement. The answer is `y 2.49*` with a full
checksum, or `y none*` when the sensor gives no number.

## End

```
< end 7 done 401 0 4.98047*F530
```

Number of the order that started the test, reason, data lines, samples that came too late, last
measurement. Reasons: `done`, `stopped`, `range` (measurement outside of the safe range), `sensor` (no
usable measurement), `math` (no usable result of the controller), `silent` (nothing heard from the app),
`hung` (the sketch itself stood still for half a second), `none` (nothing has run since the start).

## Safety

* The actuator is at zero after the start, after every test, and whenever nothing runs.
* `!` switches off at once, even in the middle of a line. The board always answers with an `end` line, and
  the app repeats `!` until it gets one.
* `.` on a line of its own is the sign of life. The app sends it every 0.25 s while something runs. After
  one second without any good line the board switches off. The answer is `run 7 0` while order 7 runs, with the
  number of samples that came too late, and otherwise the last `end` line, in case it got lost.
* If the sketch hangs, an interrupt switches the actuator off after half a second (Uno, Nano, Mega, ESP32,
  Teensy), or the board starts again (Pico).
* The board checks the measurement in every sample, before it calculates anything.
* The limits hold for everything that goes to the actuator, and never go beyond those in the sketch.
