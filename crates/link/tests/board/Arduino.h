/* Just enough of the Arduino world to run the board sketch on a computer, see board.cpp. */
#pragma once
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define A0 14
#define INPUT 0
#define OUTPUT 1
#define INPUT_PULLUP 2
#define LOW 0
#define HIGH 1
#define CHANGE 1
#if defined(ARDUINO_ARCH_ESP32)
#define IRAM_ATTR
#endif

/* On an Arduino these strings stay in the flash memory. */
class __FlashStringHelper;
#define F(text) (reinterpret_cast<const __FlashStringHelper *>(text))
#define pgm_read_byte(address) (*(const uint8_t *)(address))

unsigned long micros();
unsigned long millis();
int analogRead(int pin);
int analogReadMilliVolts(int pin);
void analogWrite(int pin, int value);
int digitalRead(int pin);
void digitalWrite(int pin, int value);
void pinMode(int pin, int mode);
inline int digitalPinToInterrupt(int pin) { return pin; }
void attachInterrupt(int number, void (*call)(), int mode);
void noInterrupts();
void interrupts();

#if defined(CORE_TEENSY)
extern void (*guardTick)();
struct IntervalTimer {
  bool begin(void (*call)(), unsigned long) { guardTick = call; return true; }
};
#endif

struct SerialPort {
  void begin(unsigned long baud);
  int available();
  int read();
  int availableForWrite();
  size_t write(const uint8_t *bytes, size_t n);
};
extern SerialPort Serial;
