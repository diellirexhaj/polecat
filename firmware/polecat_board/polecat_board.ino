/*
 * Polecat board
 *
 * Turns an Arduino Uno, Nano or Mega, an ESP32, a Raspberry Pi Pico or a Teensy into the hands and eyes
 * of the Polecat app: it measures your machine, runs the tests, and runs the finished controller.
 *
 * Change the part between the two EDIT lines until it fits your machine, load the sketch, close the
 * serial monitor and connect in the app. README.md next to this folder shows the wiring.
 *
 * SAFETY: a motor can start at any moment. Keep one hand on the power switch of the motor.
 */

#if defined(__AVR__)
#include <avr/wdt.h>
#elif defined(ARDUINO_ARCH_ESP32)
#include <esp_timer.h>
#elif defined(ARDUINO_ARCH_RP2040)
#include <hardware/watchdog.h>
#endif
#ifndef IRAM_ATTR
#define IRAM_ATTR
#endif

/* =========================================== EDIT FROM HERE =========================================== */

/* This name appears in the app. */
#define MACHINE_NAME "My machine"

/* Speed of the serial link. Choose the same in the app. */
#if defined(__AVR__)
const uint32_t SERIAL_BAUD = 115200;
#else
const uint32_t SERIAL_BAUD = 921600;
#endif

/* Limits of the actuator, here in volts. The app can make them narrower but never wider. */
const float U_MIN = -12.0f;
const float U_MAX = 12.0f;

/* What the motor gets at full PWM. An L298N keeps about 2 V for itself, so with a 12 V supply write 10. */
const float SUPPLY = 12.0f;

/* 1 = analog sensor or potentiometer, 2 = encoder, angle in rad, 3 = encoder, speed in rad/s */
#define SENSOR_KIND 1

/* 1 = driver with one PWM and one direction pin, 2 = L298N, 3 = TB6612 */
#define DRIVER_KIND 1

/* Encoder: pulses per turn of one channel, times 4, times the gear ratio. Keep the ".0f": without it a
 * small chip calculates in whole numbers up to 32767, and a larger result can even become negative. */
const float COUNTS_PER_TURN = 11.0f * 4 * 30;

#if defined(ARDUINO_ARCH_STM32)
/* On a Blue Pill the pins below are those of the USB. On a Nucleo they are fine: delete this line there. */
#error "Nobody has tried an STM32 yet. Set the pins for your board first, then delete this line."
#endif

#if defined(ARDUINO_ARCH_ESP32)
/* For the usual ESP32. The S2, S3 and C3 have other pins: look at the picture of your board. */
const int SENSOR_PIN = 34;
const int ENCODER_A = 18;
const int ENCODER_B = 19;
const int PWM_PIN = 25;     /* ENA of the L298N, PWMA of the TB6612 */
const int DIR_PIN = 26;     /* IN1, AIN1 */
const int DIR2_PIN = 27;    /* IN2, AIN2 */
const int STANDBY_PIN = 33; /* STBY of the TB6612 */
#elif defined(ARDUINO_ARCH_RP2040)
const int SENSOR_PIN = 26;
const int ENCODER_A = 2;
const int ENCODER_B = 3;
const int PWM_PIN = 16;
const int DIR_PIN = 17;
const int DIR2_PIN = 18;
const int STANDBY_PIN = 19;
const float VOLTS_PER_STEP = 3.3f / 1023;
#else
/* Uno, Nano, Mega, Teensy. Pins 2 and 3 are the ones with interrupts. */
const int SENSOR_PIN = A0;
const int ENCODER_A = 2;
const int ENCODER_B = 3;
const int PWM_PIN = 9;
const int DIR_PIN = 8;
const int DIR2_PIN = 7;
const int STANDBY_PIN = 6;
#if defined(__AVR__) || defined(ARDUINO_ARCH_RENESAS)
const float VOLTS_PER_STEP = 5.0f / 1023;
#else
const float VOLTS_PER_STEP = 3.3f / 1023;
#endif
#endif

#if SENSOR_KIND != 1
/* Every edge of both channels counts. If it counts the wrong way round, swap A and B. */
volatile long counts = 0;

void IRAM_ATTR edgeA() {
  counts = counts + (digitalRead(ENCODER_A) == digitalRead(ENCODER_B) ? -1 : 1);
}

void IRAM_ATTR edgeB() {
  counts = counts + (digitalRead(ENCODER_A) == digitalRead(ENCODER_B) ? 1 : -1);
}

long readCounts() {
  noInterrupts();
  long now = counts;
  interrupts();
  return now;
}
#endif

/* Runs once at the start. */
void beginHardware() {
#if SENSOR_KIND != 1
  pinMode(ENCODER_A, INPUT_PULLUP);
  pinMode(ENCODER_B, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(ENCODER_A), edgeA, CHANGE);
  attachInterrupt(digitalPinToInterrupt(ENCODER_B), edgeB, CHANGE);
#endif
  pinMode(PWM_PIN, OUTPUT);
  pinMode(DIR_PIN, OUTPUT);
  /* PWM on pin 9 with 3900 Hz instead of 490 Hz, so that a new command does not wait for up to 2 ms. */
#if defined(__AVR_ATmega328P__) && defined(TCCR1B)
  TCCR1B = (TCCR1B & 0xF8) | 0x02;
#elif defined(__AVR_ATmega2560__) && defined(TCCR2B)
  TCCR2B = (TCCR2B & 0xF8) | 0x02;
#endif
#if DRIVER_KIND != 1
  pinMode(DIR2_PIN, OUTPUT);
#endif
#if DRIVER_KIND == 3
  pinMode(STANDBY_PIN, OUTPUT);
  digitalWrite(STANDBY_PIN, HIGH);
#endif
}

/* Returns the measurement in the unit you want to see in the app. It is called once per sample, all the
 * time, and has to be fast: no delay(), no waiting. Return NAN when the sensor is broken, and the
 * actuator is switched off. */
float readSensor() {
#if SENSOR_KIND == 1
  /* Volts. For a potentiometer in degrees write for example: volts * 54.0f - 135.0f */
#if defined(ARDUINO_ARCH_ESP32)
  /* Corrected by the chip. It only measures well between 0.15 and 3.1 V. */
  float volts = analogReadMilliVolts(SENSOR_PIN) * 0.001f;
#else
  float volts = analogRead(SENSOR_PIN) * VOLTS_PER_STEP;
#endif
  return volts;
#elif SENSOR_KIND == 2
  return readCounts() * (6.2831853f / COUNTS_PER_TURN);
#else
  static long before = 0;
  static uint32_t then = 0;
  static float speed = 0;
  long now = readCounts();
  uint32_t t = micros();
  if (t != then) {
    float raw = (now - before) * (6.2831853f / COUNTS_PER_TURN) / ((t - then) * 1e-6f);
    /* Only whole counts per sample make the speed jump. This smooths it. 1.0f switches it off. */
    speed += 0.3f * (raw - speed);
  }
  before = now;
  then = t;
  return speed;
#endif
}

/* Gets the command in the unit of U_MIN and U_MAX, already within them. 0 has to mean "off". The guard
 * below calls it with 0 from an interrupt when the sketch hangs, so it must not wait for anything. */
void writeActuator(float u) {
  float part = u / SUPPLY;
  int duty = (int)((part < 0 ? -part : part) * 255.0f + 0.5f);
  if (duty > 255) duty = 255;
#if DRIVER_KIND == 1
  digitalWrite(DIR_PIN, u < 0 ? LOW : HIGH);
#else
  /* Both low lets the motor run out. */
  digitalWrite(DIR_PIN, u > 0 ? HIGH : LOW);
  digitalWrite(DIR2_PIN, u < 0 ? HIGH : LOW);
#endif
  analogWrite(PWM_PIN, duty);
}

/* ============================================ EDIT UP TO HERE ============================================
 *
 * Everything below is the same for all machines. PROTOCOL.md describes the lines that go over the wire.
 */

#if defined(__AVR__) && !defined(__AVR_ATmega2560__)
const uint8_t SECTIONS = 4; /* 28 bytes each, and an Uno has only 2048 */
#else
const uint8_t SECTIONS = 8;
#endif

#if defined(__AVR__)
const uint32_t FASTEST_US = 1000;
const uint32_t START_US = 5000;
const uint32_t PIECE_US = 200; /* time to write one number */
#else
const uint32_t FASTEST_US = 100;
const uint32_t START_US = 1000;
const uint32_t PIECE_US = 20;
#endif

/* What the link can carry. With its own USB a board does not care about the baud rate. */
#if defined(ARDUINO_ARCH_RP2040) || defined(CORE_TEENSY)
const uint32_t LINK_BAUD = 4000000;
#else
const uint32_t LINK_BAUD = SERIAL_BAUD;
#endif

const uint8_t LONGEST = 95;
const float NO_LIMIT = 1e30f;

enum { RUN_NONE, RUN_STEP, RUN_PRBS, RUN_CHIRP, RUN_RELAY, RUN_LOOP, RUN_FOLLOW };

/* ---- Settings ---- */

uint32_t period;
float uMin, uMax, safeMin, safeMax;

/* The controller, with the names of the Recipe in the app. */
struct {
  float gain, kp, kiHalf, dKeep, dGain, b, c;
  float rKeep, ffReference, ffVelocity, ffAcceleration;
  float uMin, uMax, back, sign;
  bool hold;
  uint8_t sections;
  float q[SECTIONS][5]; /* b0 b1 b2 a1 a2 */
} ctl;
uint16_t have; /* one bit for each piece of the controller that has arrived */

struct {
  float r, r1, r2, e1, ed1, integral, d;
  float rest;             /* what was too small to be added to the integral */
  float s[SECTIONS][2];
} mem;

/* ---- The running test ---- */

uint8_t mode = RUN_NONE;
uint16_t runId;
uint32_t every, last;     /* samples per slot, number of the last slot */
uint32_t phase, slot;     /* where we are: sample in the slot, slot */
uint32_t elapsed;         /* us since the start */
float a, b, c, d;         /* step, loop: from, to, slot of the step
                             prbs:       bias, size, slots between two switches
                             chirp:      bias, size, turns per slot, growth per slot
                             relay:      bias, size, band */
float wish;               /* actuator or reference in this slot */
float turns, centre;
bool up, begun;
uint16_t noise;           /* shift register of the switching test */
uint32_t sent, late;

const __FlashStringHelper *endReason = 0;
float endValue;

float seen = NAN;         /* newest measurement */

uint32_t due;             /* when the next sample is due */
uint32_t heard;           /* when the app last gave a sign of life, in ms */
bool greeted = false;
bool answer = false;
uint16_t lastOrder;

/* A number that no machine has, or none at all. Twice the limit, because small chips read "1e30" with a
 * little error. */
bool isBad(float x) {
  return !(x >= -2 * NO_LIMIT && x <= 2 * NO_LIMIT);
}

/* ---- Guard ----
 * All other protection is part of loop(). If the sketch hangs, for example in a sensor library or because
 * the computer does not take the data, this switches the actuator off after half a second. */

const uint32_t HANGS_MS = 500;
volatile bool hung = false;
volatile uint32_t alive = 0; /* when loop() last came by, in ms */

void switchOff() {
  hung = true;
  writeActuator(0);
}

void IRAM_ATTR lookAfter() {
  if ((uint32_t)(millis() - alive) > HANGS_MS) switchOff();
}

#if defined(ARDUINO_ARCH_ESP32)
void lookAgain(void *) { lookAfter(); }

void beginGuard() {
  esp_timer_create_args_t what = {};
  what.callback = lookAgain;
  what.name = "guard";
  esp_timer_handle_t timer;
  if (esp_timer_create(&what, &timer) == ESP_OK) esp_timer_start_periodic(timer, 100000);
}
void iAmAlive() { alive = millis(); }

#elif defined(CORE_TEENSY)
IntervalTimer guardTimer;
void beginGuard() { guardTimer.begin(lookAfter, 100000); }
void iAmAlive() { alive = millis(); }

#elif defined(ARDUINO_ARCH_RP2040)
/* Starts the board again. All pins are open then, and the resistor at the PWM pin keeps the motor off. */
void beginGuard() { watchdog_enable(HANGS_MS, true); }
void iAmAlive() { watchdog_update(); }

#elif defined(__AVR__) && defined(WDTCSR) && defined(WDT_vect)
/* The watchdog as an interrupt. A real reset would never end with the boot loader of an old Nano. */
ISR(WDT_vect) { switchOff(); }

void beginGuard() {
  noInterrupts();
  wdt_reset();
  MCUSR &= ~_BV(WDRF);
  WDTCSR = _BV(WDCE) | _BV(WDE);
  WDTCSR = _BV(WDIE) | _BV(WDP2) | _BV(WDP0); /* 0.5 s */
  interrupts();
}
void iAmAlive() { wdt_reset(); }

#else
/* No guard for this chip yet. The other protections work. */
void beginGuard() {}
void iAmAlive() { alive = millis(); }
#endif

/* ---- Writing lines ---- */

uint16_t sum = 0xFFFF;

/* CRC-16, polynomial 0x1021 */
uint16_t addToSum(uint16_t s, uint8_t ch) {
  s = (uint16_t)((uint16_t)(s << 8) | (s >> 8)) ^ ch;
  s ^= (uint16_t)((s & 0xFF) >> 4);
  s ^= (uint16_t)(s << 12);
  s ^= (uint16_t)((s & 0xFF) << 5);
  return s;
}

void put(const char *text, uint8_t n) {
  for (uint8_t i = 0; i < n; i++) sum = addToSum(sum, text[i]);
  Serial.write((const uint8_t *)text, n);
}

void say(const __FlashStringHelper *text) {
  const char *p = (const char *)text;
  char ch;
  while ((ch = (char)pgm_read_byte(p++)) != 0) put(&ch, 1);
}

char hexDigit(uint8_t v) {
  v &= 15;
  return (char)(v < 10 ? '0' + v : 'A' + v - 10);
}

void endLine(uint8_t digits) {
  char t[6];
  uint8_t n = 0;
  t[n++] = '*';
  while (digits--) t[n++] = hexDigit((uint8_t)(sum >> (4 * digits)));
  t[n++] = '\n';
  Serial.write((const uint8_t *)t, n);
  sum = 0xFFFF;
}

const uint32_t POWERS[10] = { 1000000000UL, 100000000UL, 10000000UL, 1000000UL, 100000UL, 10000UL, 1000UL, 100UL, 10UL, 1UL };

/* Subtracting is much faster than dividing on a small chip. */
uint8_t digitsOf(char *t, uint32_t v) {
  uint8_t n = 0;
  for (uint8_t i = 0; i < 10; i++) {
    char ch = '0';
    while (v >= POWERS[i]) {
      v -= POWERS[i];
      ch++;
    }
    if (ch != '0' || n > 0 || i == 9) t[n++] = ch;
  }
  return n;
}

void sayInteger(uint32_t v) {
  char t[10];
  put(t, digitsOf(t, v));
}

/* Six digits, whatever the size. Serial.print would give two decimals and lose small numbers. */
void sayNumber(float v) {
  char t[16], digits[10];
  uint8_t n = 0;
  if (v < 0) {
    v = -v;
    t[n++] = '-';
  }
  if (!(v >= 1e-30f)) {
    put("0", 1);
    return;
  }
  if (v > NO_LIMIT) v = NO_LIMIT; /* infinity would never get smaller below */
  int8_t e = 0;
  while (v >= 999999.5f) {
    v *= 0.1f;
    e++;
  }
  while (v < 99999.95f) {
    v *= 10.0f;
    e--;
  }
  uint8_t count = digitsOf(digits, (uint32_t)(v + 0.5f));
  e += count; /* now the number of digits before the point */
  while (count > 1 && digits[count - 1] == '0') count--;
  if (e > 7 || e < -2) {
    t[n++] = digits[0];
    if (count > 1) t[n++] = '.';
    for (uint8_t i = 1; i < count; i++) t[n++] = digits[i];
    t[n++] = 'e';
    e--;
    if (e < 0) {
      t[n++] = '-';
      e = -e;
    }
    n += digitsOf(t + n, e);
  } else {
    if (e <= 0) {
      t[n++] = '0';
      t[n++] = '.';
      for (int8_t i = e; i < 0; i++) t[n++] = '0';
    }
    for (int8_t i = 0; i < count || i < e; i++) {
      if (i == e && i > 0) t[n++] = '.';
      t[n++] = i < count ? digits[i] : '0';
    }
  }
  put(t, n);
}

/* ---- Data lines ----
 * They are written in pieces while the board waits for the next sample, so that they delay nothing. */

struct {
  uint32_t t;
  float r, y, u;
} row;
uint8_t piece = 0; /* next piece of the row, 0 when there is nothing to write */

void sendPiece() {
  if (piece == 1) {
    sayInteger(row.t);
  } else if (piece == 5) {
    endLine(2);
    piece = 0;
    return;
  } else {
    put(" ", 1);
    sayNumber(piece == 2 ? row.r : piece == 3 ? row.y : row.u);
  }
  piece++;
}

/* Other lines must not land in the middle of a data line. */
void finishRow() {
  while (piece) sendPiece();
}

bool roomToSend() {
#if defined(__MBED__) || defined(ARDUINO_ARCH_MBED)
  return true; /* this core does not tell */
#else
  return Serial.availableForWrite() >= 16;
#endif
}

void sayHello() {
  finishRow();
  say(F("hello 1 "));
  sayInteger(period);
  put(" ", 1);
  sayNumber(U_MIN);
  put(" ", 1);
  sayNumber(U_MAX);
  put(" ", 1);
  sayInteger(SECTIONS);
  put(" ", 1);
  sayInteger(FASTEST_US);
  put(" ", 1);
  sayInteger(LINK_BAUD);
  say(F(" " MACHINE_NAME));
  endLine(4);
}

void sayMeasurement() {
  finishRow();
  say(F("y "));
  if (isBad(seen)) say(F("none"));
  else sayNumber(seen);
  endLine(4);
}

void sayEnd() {
  finishRow();
  say(F("end "));
  sayInteger(runId);
  put(" ", 1);
  say(endReason ? endReason : F("none"));
  put(" ", 1);
  sayInteger(sent);
  put(" ", 1);
  sayInteger(late);
  put(" ", 1);
  sayNumber(endValue);
  endLine(4);
}

/* ---- The controller ---- */

/* Starts calmly at the measurement y, with output zero. */
void resetControl(float y) {
  mem.r = mem.r1 = mem.r2 = y;
  mem.e1 = 0;
  mem.ed1 = (ctl.c - 1) * y;
  mem.integral = ctl.kp * (1 - ctl.b) * y;
  mem.rest = 0;
  mem.d = 0;
  for (uint8_t i = 0; i < SECTIONS; i++) mem.s[i][0] = mem.s[i][1] = 0;
}

/* The same steps in the same order as Digital::step in the app. */
float control(float reference, float y) {
  mem.r = ctl.rKeep * mem.r + (1 - ctl.rKeep) * reference;
  float r = mem.r;
  float e = r - y;
  float ed = ctl.c * r - y;
  mem.d = ctl.dKeep * mem.d + ctl.dGain * (ed - mem.ed1);
  float grow = ctl.kiHalf * (e + mem.e1);
  float v = ctl.kp * (ctl.b * r - y) + (mem.integral + grow) + mem.d;
  for (uint8_t i = 0; i < ctl.sections; i++) {
    const float *q = ctl.q[i];
    float *s = mem.s[i];
    float out = q[0] * v + s[0];
    s[0] = q[1] * v - q[3] * out + s[1];
    s[1] = q[2] * v - q[4] * out;
    v = out;
  }
  v = ctl.gain * v + ctl.ffReference * r + ctl.ffVelocity * (r - mem.r1)
      + ctl.ffAcceleration * (r - 2 * mem.r1 + mem.r2);
  if (isBad(v)) return NAN;
  float u = v;
  if (u < ctl.uMin) u = ctl.uMin;
  if (u > ctl.uMax) u = ctl.uMax;
  /* The limits of the board come last, so nothing gets past them. */
  if (u < uMin) u = uMin;
  if (u > uMax) u = uMax;
  bool pushes = (v - u) * e * ctl.sign > 0;
  if (!(ctl.hold && pushes)) {
    /* At fast sample times each step is so small that a float would lose it. The rest is kept for the
     * next time (Kahan). */
    grow += ctl.back * (u - v) + mem.rest;
    float grown = mem.integral + grow;
    mem.rest = grow - (grown - mem.integral);
    mem.integral = grown;
  }
  mem.e1 = e;
  mem.ed1 = ed;
  mem.r2 = mem.r1;
  mem.r1 = r;
  return u;
}

/* ---- Tests ---- */

void finish(const __FlashStringHelper *reason, float value) {
  mode = RUN_NONE;
  writeActuator(0);
  endReason = reason;
  endValue = value;
  answer = false;
  sayEnd();
}

/* The input for a new slot. */
void enterSlot() {
  if (mode == RUN_STEP || mode >= RUN_LOOP) {
    wish = slot >= (uint32_t)c ? b : a;
  } else if (slot == 0) {
    return; /* open loop tests begin at rest */
  } else if (mode == RUN_PRBS) {
    if ((slot - 1) % (uint32_t)c == 0) {
      wish = noise & 1 ? a + b : a - b;
      noise = noise & 1 ? (noise >> 1) ^ 0xB400 : noise >> 1;
    }
  } else if (mode == RUN_CHIRP) {
    wish = a + b * sinf(6.2831853f * turns);
    turns += c;
    if (turns >= 1) turns -= 1;
    c += c * d;
  }
}

void nextSample() {
  elapsed += period;
  if (++phase == every) {
    phase = 0;
    slot++;
    enterSlot();
  }
}

void tick() {
  float y = readSensor();
  seen = y;
  if (mode == RUN_NONE) {
    writeActuator(0);
    return;
  }
  if (isBad(y)) return finish(F("sensor"), 0);
  if (y < safeMin || y > safeMax) return finish(F("range"), y);
  if (mode != RUN_FOLLOW && slot > last) return finish(F("done"), y);

  float r = 0, u = 0;
  if (mode >= RUN_LOOP) {
    if (!begun) resetControl(y);
    begun = true;
    r = wish;
    u = control(r, y);
  } else if (slot > 0) {
    if (mode == RUN_RELAY) {
      if (y > centre + c) up = false;
      if (y < centre - c) up = true;
      wish = up ? a + b : a - b;
    }
    u = wish;
    if (u < uMin) u = uMin;
    if (u > uMax) u = uMax;
  } else {
    /* The actuator rests. The relay will switch around the mean of these samples. */
    centre += (y - centre) / (phase + 1);
  }
  if (isBad(u)) return finish(F("math"), y);
  writeActuator(u);

  /* If the last row is still being written, this one is lost and the app fills the gap. */
  if (phase == 0) {
    sent++;
    if (!piece) {
      row.t = elapsed;
      row.r = r;
      row.y = y;
      row.u = u;
      piece = 1;
    }
  }
  nextSample();
}

/* ---- Orders from the app ---- */

char line[LONGEST + 1];
uint8_t length = 0;
const char *order; /* the word that says what to do */
float num[6];        /* the numbers behind it */
uint8_t count;

bool is(const __FlashStringHelper *name, uint8_t numbers) {
  const char *p = (const char *)name;
  const char *w = order;
  char ch;
  do {
    ch = (char)pgm_read_byte(p++);
    if (ch != *w++) return false;
  } while (ch);
  return count == numbers;
}

void defaults() {
  period = START_US;
  uMin = U_MIN;
  uMax = U_MAX;
  safeMin = -NO_LIMIT;
  safeMax = NO_LIMIT;
  have = 0;
  due = micros(); /* a slow schedule from before must not delay the next test */
}

/* Returns 0, or why it cannot be done. */
const __FlashStringHelper *carryOut(uint16_t id) {
  if (mode >= RUN_LOOP && is(F("ref"), 1)) {
    a = b = wish = num[0];
    return 0;
  }
  if (mode != RUN_NONE) return F("busy");

  if (is(F("rate"), 1)) {
    if (!(num[0] >= FASTEST_US && num[0] <= 1e7f)) return F("fast");
    if ((uint32_t)num[0] != period) {
      period = (uint32_t)num[0];
      have = 0; /* the numbers of a controller belong to its sample time */
      due = micros();
    }
    return 0;
  }
  if (is(F("limits"), 2)) {
    /* The app has read our limits as text, so allow for the rounding, but never go beyond them. */
    const float rounding = 1e-5f * (U_MAX - U_MIN);
    if (!(num[0] < num[1] && num[0] >= U_MIN - rounding && num[1] <= U_MAX + rounding)) return F("range");
    uMin = num[0] > U_MIN ? num[0] : U_MIN;
    uMax = num[1] < U_MAX ? num[1] : U_MAX;
    return 0;
  }
  if (is(F("safe"), 0)) {
    safeMin = -NO_LIMIT;
    safeMax = NO_LIMIT;
    return 0;
  }
  if (is(F("safe"), 2)) {
    if (!(num[0] < num[1])) return F("range");
    safeMin = num[0];
    safeMax = num[1];
    return 0;
  }

  /* The controller comes in pieces, and runs only when all of them are here. */
  if (is(F("new"), 2)) {
    if (!(num[0] >= 0 && num[0] <= SECTIONS)) return F("sections");
    if ((uint32_t)num[1] != period) return F("fast");
    ctl.sections = (uint8_t)num[0];
    have = 0;
    return 0;
  }
  if (is(F("pi"), 3)) {
    ctl.kp = num[0];
    ctl.kiHalf = num[1];
    ctl.b = num[2];
    have |= 1;
    return 0;
  }
  if (is(F("d"), 3)) {
    ctl.dKeep = num[0];
    ctl.dGain = num[1];
    ctl.c = num[2];
    have |= 2;
    return 0;
  }
  if (is(F("pre"), 4)) {
    ctl.rKeep = num[0];
    ctl.ffReference = num[1];
    ctl.ffVelocity = num[2];
    ctl.ffAcceleration = num[3];
    have |= 4;
    return 0;
  }
  if (is(F("out"), 3)) {
    ctl.gain = num[0];
    ctl.uMin = num[1];
    ctl.uMax = num[2];
    have |= 8;
    return 0;
  }
  if (is(F("wind"), 3)) {
    ctl.hold = num[0] != 0;
    ctl.back = num[1];
    ctl.sign = num[2];
    have |= 16;
    return 0;
  }
  if (is(F("sec"), 6)) {
    if (!(num[0] >= 0 && num[0] < ctl.sections)) return F("sections");
    for (uint8_t i = 0; i < 5; i++) ctl.q[(uint8_t)num[0]][i] = num[i + 1];
    have |= (uint16_t)(32U << (uint8_t)num[0]);
    return 0;
  }

  uint8_t kind = is(F("step"), 5)    ? RUN_STEP
                 : is(F("prbs"), 5)  ? RUN_PRBS
                 : is(F("chirp"), 6) ? RUN_CHIRP
                 : is(F("relay"), 5) ? RUN_RELAY
                 : is(F("loop"), 5)  ? RUN_LOOP
                 : is(F("follow"), 2) ? RUN_FOLLOW
                                      : RUN_NONE;
  if (kind == RUN_NONE || !(num[0] >= 1 && num[0] <= 1e7f)) return F("what");
  if (kind >= RUN_LOOP && have != (uint16_t)((32UL << ctl.sections) - 1)) return F("controller");
  every = (uint32_t)num[0];
  if (kind == RUN_FOLLOW) {
    a = b = num[1];
    c = 0;
  } else {
    if (!(num[1] >= 1 && num[1] <= 1e7f && num[4] >= 0)) return F("what");
    if (kind == RUN_PRBS && !(num[4] >= 1 && num[4] <= 1e7f)) return F("what");
    last = (uint32_t)num[1];
    a = num[2];
    b = num[3];
    c = num[4];
    d = num[5];
  }
  runId = id;
  phase = slot = elapsed = sent = late = 0;
  wish = turns = centre = 0;
  noise = 0xACE1;
  up = true;
  begun = false;
  mode = kind;
  enterSlot();
  return 0;
}

bool sumIsRight(const char *star) {
  uint16_t s = 0xFFFF;
  for (const char *p = line; p < star; p++) s = addToSum(s, *p);
  for (uint8_t i = 0; i < 4; i++) {
    if (star[1 + i] != hexDigit((uint8_t)(s >> (12 - 4 * i)))) return false;
  }
  return star[5] == 0;
}

void obey(bool fits) {
  if (line[0] == 0) return;
  if (line[0] == '.' && line[1] == 0) {
    heard = millis();
    if (mode == RUN_NONE) sayEnd();
    else answer = true;
    return;
  }
  if (line[0] == '?' && line[1] == 0) return sayHello();
  if (line[0] == 'y' && line[1] == 0) return sayMeasurement();
  char *star = strrchr(line, '*');
  if (!fits || !star || !sumIsRight(star)) {
    finishRow();
    say(F("bad"));
    return endLine(4);
  }
  heard = millis();
  *star = 0;
  char *p;
  uint16_t id = (uint16_t)strtoul(line, &p, 10);
  while (*p == ' ') p++;
  order = p;
  while (*p && *p != ' ') p++;
  if (*p) *p++ = 0;
  bool fine = true;
  for (count = 0; *p && fine; count++) {
    char *end;
    float v = (float)strtod(p, &end);
    fine = count < 6 && end != p && (*end == 0 || *end == ' ') && !isBad(v);
    if (fine) num[count] = v;
    p = *end ? end + 1 : end;
  }
  if (is(F("hello"), 0)) {
    /* A new app does not know what the last one has set, so everything goes back to the start. */
    if (mode != RUN_NONE) finish(F("stopped"), 0);
    defaults();
    greeted = true;
    lastOrder = 0;
    return sayHello();
  }
  const __FlashStringHelper *why = 0;
  /* The same order again: only the answer got lost. Doing it twice would start a test twice. */
  if (!greeted || id != lastOrder) {
    why = !greeted ? F("hello") : !fine ? F("what") : carryOut(id);
  }
  finishRow();
  if (why) {
    say(F("no "));
    sayInteger(id);
    put(" ", 1);
    say(why);
  } else {
    lastOrder = id;
    say(F("ok "));
    sayInteger(id);
  }
  endLine(4);
}

void readSerial() {
  while (Serial.available() > 0) {
    char ch = (char)Serial.read();
    if (ch == '!') {
      /* Works at once, even in the middle of a line. */
      length = 0;
      if (mode != RUN_NONE) finish(F("stopped"), 0);
      else sayEnd();
    } else if (ch == '\n') {
      bool fits = length <= LONGEST;
      line[fits ? length : LONGEST] = 0;
      length = 0;
      return obey(fits);
    } else if (ch != '\r') {
      if (length < LONGEST) line[length] = ch;
      if (length < 255) length++;
    }
  }
}

/* ---- Start and loop ---- */

void setup() {
  beginHardware();
  writeActuator(0);
  defaults();
  Serial.begin(SERIAL_BAUD);
  /* The last line from before the start may have been cut in the middle. */
  Serial.write((const uint8_t *)"\n", 1);
  say(F("boot"));
  endLine(4);
  due = micros();
  iAmAlive();
  beginGuard();
}

void loop() {
  static bool wrote = false; /* at least one piece of data per sample, however little time there is */
  iAmAlive();
  if (hung) {
    /* The guard has switched off. The test must not go on as if nothing had happened. */
    hung = false;
    if (mode != RUN_NONE) finish(F("hung"), 0);
  }
  readSerial();
  if (mode != RUN_NONE && (uint32_t)(millis() - heard) > 1000) finish(F("silent"), 0);

  /* The difference is right even when micros() starts over, which happens every 71 minutes. */
  uint32_t behind = (uint32_t)micros() - due;
  if (behind >= 0x80000000UL) {
    uint32_t left = 0 - behind;
    if (piece && roomToSend() && (left > PIECE_US || !wrote)) {
      sendPiece();
      wrote = true;
    } else if (!piece && answer && roomToSend()) {
      answer = false;
      say(F("run "));
      sayInteger(runId);
      put(" ", 1);
      sayInteger(late);
      endLine(4);
    }
    return;
  }
  /* With a slow sensor there is never time to wait. The data has to go out all the same. */
  if (piece && !wrote && roomToSend()) sendPiece();
  while (behind >= period) {
    /* A whole sample was missed. The clock of the test goes on, so that everything stays in time. */
    behind -= period;
    due += period;
    if (mode != RUN_NONE) {
      late++;
      nextSample();
    }
  }
  due += period;
  wrote = false;
  tick();
}
