/* Just enough of the Arduino world to compile a sketch on a computer. */
#pragma once
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define A0 14
#define A1 15
#define OUTPUT 1
#define INPUT 0
#define HIGH 1
#define LOW 0
enum LookaheadMode { SKIP_ALL, SKIP_NONE, SKIP_WHITESPACE };
unsigned long micros();
unsigned long millis();
int analogRead(int);
void analogWrite(int, int);
void digitalWrite(int, int);
void pinMode(int, int);
struct SerialPort {
  void begin(long);
  int available();
  int read();
  float parseFloat(LookaheadMode);
  void print(const char *);
  void print(char);
  void print(long);
  void print(unsigned long);
  void print(int);
  void print(double, int = 2);
  void println();
  void println(const char *);
};
extern SerialPort Serial;
