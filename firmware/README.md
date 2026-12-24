# The sketch for the board

`polecat_board/polecat_board.ino` runs on Arduino Uno, Nano and Mega, ESP32, Raspberry Pi Pico
(RP2040) and Teensy. It measures your machine for the Polecat app, runs the tests, and runs the
finished controller. It needs no library.

## Safety first

* **Keep one hand on the switch of the motor supply.** A motor can start at any moment.
* Take the load off or hold the machine down for the first try. Nothing should break when the motor runs
  into its end.
* Start with small limits in the app, for example ±2 V, and make them larger when everything turns the
  right way.
* Set the safe range of the measurement in the app. The board switches off by itself when it is left.
* Put a resistor of 10 kΩ from the PWM pin to ground. While the board starts, its pins are open, and
  without the resistor the motor may twitch.

The board also switches off when the app closes, when the cable is pulled, or when the sensor gives no
number. If the program on the board itself hangs, for example in a sensor library, a second guard steps in
after half a second:

* Uno, Nano, Mega, ESP32 and Teensy: an interrupt switches the actuator off, and the app says that the board
  hung.
* Pico: the watchdog starts the board again. Its pins are open then, so the resistor from above matters.
* Other chips have no such guard yet.

Nothing here helps when a wire of the sensor breaks and the number still looks right. Set the safe range.

## Wiring

Give the motor its own supply. Never run it from the 5 V pin of the board. **Connect the ground of the
motor supply with the ground of the board**, otherwise nothing works reliably.

| | Uno, Nano, Mega, Teensy | ESP32 | Pico |
|---|---|---|---|
| Analog sensor or middle pin of a potentiometer | A0 | 34 | GP26 |
| Encoder A, B | 2, 3 | 18, 19 | GP2, GP3 |
| PWM (L298N: ENA, TB6612: PWMA) | 9 | 25 | GP16 |
| Direction (L298N: IN1, TB6612: AIN1) | 8 | 26 | GP17 |
| Second direction (IN2, AIN2) | 7 | 27 | GP18 |
| TB6612: STBY | 6 | 33 | GP19 |

* A potentiometer gets the 5 V (Uno, Nano, Mega) or 3.3 V (all others) of the board and ground on its
  outer pins. More than 3.3 V on a pin destroys an ESP32, a Pico and most Teensys. This also holds for the
  outputs of an encoder.
* The analog input of an ESP32 only works between about 0.15 V and 3.1 V. Keep the potentiometer away from
  its ends, or its last degrees all look the same.
* L298N: take the jumper off ENA. It loses about 2 V, so a motor on a 12 V supply gets 10 V. Write what
  the motor really gets into `SUPPLY`. A TB6612 loses almost nothing.
* An ESP32-S2, S3 or C3 has other pins. Change the numbers at the top of the sketch.

## Loading

1. Open the sketch in the Arduino IDE and choose your board and its port. An ESP32 needs version 2 or newer
   of its board package.
2. Change the part between the two EDIT lines: name, limits, supply voltage, kind of sensor and driver.
   For another sensor or driver write your own lines in `readSensor()` and `writeActuator()`.
3. Upload it. Leave the motor supply off.
4. Close the serial monitor. Only one program can use the port.

## What to do first

1. Connect in the app. The baud rate is 115200 for Uno, Nano and Mega and 921600 for the others, or what
   you wrote into the sketch.
2. With the motor supply still off, start a small step test and turn the machine by hand. The measurement
   has to follow, in the right unit.
3. Switch the supply on and make a step with a small positive value. **The measurement has to rise.** If
   it falls, swap the two wires of the motor, or A and B of the encoder. A controller would run away
   otherwise.
4. Now measure the machine with a larger step or the switching test.

## When something is wrong

| What you see | What helps |
|---|---|
| The board does not answer | Right port? Sketch loaded? Serial monitor closed? |
| Something arrives that cannot be read | The baud rate in the app is not the one in the sketch |
| The board started again by itself | The motor pulls the supply down. Give it its own, with a capacitor of 470 µF or more |
| The board was too slow | Choose a longer sample time. 5 ms is a good start for an Uno (1 ms is the least it takes), 1 ms for the others |
| The motor hums but does not turn | Small motors have friction and the PWM of an Uno (3.9 kHz) can be heard. Use larger steps |
| The speed from the encoder jumps | Whole counts per sample are coarse at short sample times. Use a longer one or more smoothing in `readSensor()` |

`PROTOCOL.md` describes the lines on the wire, for other programs or other boards.
