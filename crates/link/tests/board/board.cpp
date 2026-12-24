/* A chip made of software: runs the sketch with its own clock and a serial link that is as slow and
 * has buffers as small as those of an Uno. firmware.rs holds the machine and moves the time.
 *
 * From the test:  'W' length(2) bytes    characters for the board
 *                 'T' microseconds(4)    let this much time pass
 * To the test:    'S'                    the sketch reads its sensor, answer is a double
 *                 'U' float              the sketch moves the actuator
 *                 'D' length(4) bytes    the time has passed, and this came out of the serial port
 */
#include "Arduino.h"
#include <deque>
#include <utility>
#include <vector>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

static double sense();
static void move(float u);

#include "sketch.cpp"

const int BUFFER = 64;

static double now;
static double perByte = 1;
static double senseTime; /* how long the sensor takes, in us */
static double sentUntil; /* when the last character in the send buffer is out */
static double comesUntil;
static std::deque<std::pair<double, uint8_t>> coming;
static std::deque<uint8_t> received;
static std::vector<uint8_t> out;

void noInterrupts() {}
void interrupts() {}
unsigned long micros() { return (uint32_t)(uint64_t)now; }
unsigned long millis() { return (uint32_t)((uint64_t)now / 1000); }

SerialPort Serial;

void SerialPort::begin(unsigned long baud) { perByte = 1e7 / baud; }

int SerialPort::available() {
  while (!coming.empty() && coming.front().first <= now) {
    /* A full buffer loses characters, like on the real chip. */
    if (received.size() < BUFFER) received.push_back(coming.front().second);
    coming.pop_front();
  }
  return (int)received.size();
}

int SerialPort::read() {
  if (!available()) return -1;
  int ch = received.front();
  received.pop_front();
  return ch;
}

int SerialPort::availableForWrite() {
  double waiting = sentUntil > now ? ceil((sentUntil - now) / perByte) : 0;
  return BUFFER - 1 - (int)waiting;
}

size_t SerialPort::write(const uint8_t *bytes, size_t n) {
  for (size_t i = 0; i < n; i++) {
    /* A full buffer makes the sketch wait. */
    while (availableForWrite() <= 0) now += perByte;
    if (sentUntil < now) sentUntil = now;
    sentUntil += perByte;
    out.push_back(bytes[i]);
  }
  return n;
}

static void get(void *into, size_t n) {
  if (fread(into, 1, n, stdin) != n) exit(0);
}

static double sense() {
  double y;
  fputc('S', stdout);
  fflush(stdout);
  get(&y, 8);
  now += senseTime;
  return y;
}

static void move(float u) {
  fputc('U', stdout);
  fwrite(&u, 4, 1, stdout);
}

int main(int argc, char **argv) {
#ifdef _WIN32
  _setmode(_fileno(stdin), _O_BINARY);
  _setmode(_fileno(stdout), _O_BINARY);
#endif
  if (argc == 3) {
    now = atof(argv[1]);
    senseTime = atof(argv[2]);
  }
  setup();
  double end = now;
  for (;;) {
    uint8_t what;
    get(&what, 1);
    if (what == 'W') {
      uint16_t n;
      get(&n, 2);
      if (comesUntil < now) comesUntil = now;
      while (n--) {
        uint8_t ch;
        get(&ch, 1);
        comesUntil += perByte;
        coming.push_back(std::make_pair(comesUntil, ch));
      }
    } else {
      uint32_t us;
      get(&us, 4);
      end += us;
      while (now < end) {
        loop();
        now += 4;
      }
      uint32_t n = (uint32_t)out.size();
      fputc('D', stdout);
      fwrite(&n, 4, 1, stdout);
      fwrite(out.data(), 1, n, stdout);
      fflush(stdout);
      out.clear();
    }
  }
}
