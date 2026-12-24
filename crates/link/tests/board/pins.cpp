/* Checks the part of the sketch that people edit, as it is delivered: does the right pin move? */
#include "Arduino.h"

static int level[64], mode_[64], pwm[64], analog_ = 512;
static void (*edge[64])();
static uint32_t clock_;
uint32_t watchdogTime, watchdogFed;
void (*guardCall)(void *);
void (*guardTick)();

#include "sketch.cpp"

unsigned long micros() { return clock_; }
unsigned long millis() { return clock_ / 1000; }
int analogRead(int) { return analog_; }
int analogReadMilliVolts(int) { return 1650; }
void analogWrite(int pin, int value) { pwm[pin] = value; }
int digitalRead(int pin) { return level[pin]; }
void digitalWrite(int pin, int value) { level[pin] = value; }
void pinMode(int pin, int m) { mode_[pin] = m; }
void attachInterrupt(int number, void (*call)(), int) { edge[number] = call; }
void noInterrupts() {}
void interrupts() {}
SerialPort Serial;
void SerialPort::begin(unsigned long) {}
int SerialPort::available() { return 0; }
int SerialPort::read() { return -1; }
int SerialPort::availableForWrite() { return 63; }
size_t SerialPort::write(const uint8_t *, size_t n) { return n; }

static void expect(bool good, const char *what) {
  if (!good) {
    printf("%s\n", what);
    exit(1);
  }
}

static void turn(int pin) {
  level[pin] = !level[pin];
  if (edge[pin]) edge[pin]();
}

int main() {
  level[PWM_PIN] = pwm[PWM_PIN] = 77;
  setup();
  expect(pwm[PWM_PIN] == 0, "the actuator is on after the start");
  expect(mode_[PWM_PIN] == OUTPUT && mode_[DIR_PIN] == OUTPUT, "the pins of the driver are no outputs");
  writeActuator(SUPPLY / 2);
  expect(pwm[PWM_PIN] == 128 && level[DIR_PIN] == HIGH, "half power forward");
  writeActuator(-SUPPLY);
  expect(pwm[PWM_PIN] == 255 && level[DIR_PIN] == LOW, "full power backward");
  writeActuator(-3 * SUPPLY);
  expect(pwm[PWM_PIN] == 255, "more than full power");
#if DRIVER_KIND != 1
  expect(level[DIR2_PIN] == HIGH && mode_[DIR2_PIN] == OUTPUT, "second direction pin");
  writeActuator(0);
  expect(level[DIR_PIN] == LOW && level[DIR2_PIN] == LOW, "both low when off");
#endif
#if DRIVER_KIND == 3
  expect(level[STANDBY_PIN] == HIGH && mode_[STANDBY_PIN] == OUTPUT, "the driver sleeps");
#endif
  writeActuator(0);
  expect(pwm[PWM_PIN] == 0, "off");
#if SENSOR_KIND == 1 && defined(ARDUINO_ARCH_ESP32)
  expect(fabs(readSensor() - 1.65) < 1e-5, "volts");
#elif SENSOR_KIND == 1
  expect(fabs(readSensor() - 512 * VOLTS_PER_STEP) < 1e-5, "volts");
#else
  expect(mode_[ENCODER_A] == INPUT_PULLUP, "the encoder needs its resistors");
  readSensor();
  /* A comes before B, one whole turn, then half a turn back. */
  for (int i = 0; i < (int)COUNTS_PER_TURN / 2; i++) turn(i % 2 ? ENCODER_B : ENCODER_A);
  clock_ += 100000;
#if SENSOR_KIND == 2
  expect(fabs(readSensor() - 3.14159265) < 1e-4, "half a turn");
#else
  expect(fabs(readSensor() - 0.3 * 31.4159265) < 1e-3, "the first part of the speed");
  for (int k = 0; k < 40; k++) {
    for (int i = 0; i < (int)COUNTS_PER_TURN / 2; i++) turn(i % 2 ? ENCODER_B : ENCODER_A);
    clock_ += 100000;
    readSensor();
  }
#endif
  int before = readCounts();
  for (int i = 0; i < 40; i++) turn(i % 2 ? ENCODER_A : ENCODER_B);
  expect(readCounts() == before - 40, "backward");
#endif
  /* The sketch hangs while the motor runs. */
  loop();
  mode = RUN_FOLLOW;
  heard = millis();
  writeActuator(SUPPLY);
#if defined(__AVR__)
  expect(WDTCSR == (_BV(WDIE) | _BV(WDP2) | _BV(WDP0)), "the watchdog has to call the interrupt after half a second");
  int fed = wdtFed_;
  loop();
  expect(wdtFed_ == fed + 1, "the watchdog gets no food");
  mode = RUN_FOLLOW;
  writeActuator(SUPPLY);
  watchdogInterrupt();
#elif defined(ARDUINO_ARCH_ESP32) || defined(CORE_TEENSY)
#if defined(CORE_TEENSY)
#define TICK guardTick()
#else
#define TICK guardCall(0)
#endif
  clock_ += 400000;
  TICK;
  expect(pwm[PWM_PIN] == 255, "the guard was too early");
  clock_ += 200000;
  TICK;
#endif
#if defined(ARDUINO_ARCH_RP2040)
  uint32_t fed = watchdogFed;
  loop();
  expect(watchdogTime == 500 && watchdogFed == fed + 1, "the watchdog of the Pico");
#else
  expect(pwm[PWM_PIN] == 0, "the guard did not switch off");
  heard = millis();
  loop();
  expect(mode == RUN_NONE && !strcmp((const char *)endReason, "hung"), "the test went on after the sketch had hung");
#endif
  printf("good");
  return 0;
}
