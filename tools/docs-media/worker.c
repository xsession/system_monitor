// A stand-in for a program: holds memory and works the processor in waves.
//   worker MIB PERCENT [WAVE_SECONDS] [THREADS]. PERCENT is of one thread.
#include <math.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec + t.tv_nsec / 1e9;
}

static double percent = 1, wave = 60, begin;

static void *work(void *unused) {
  volatile double x = 1;
  for (;;) {
    double t = now(), share = percent / 100 * (0.5 + 0.5 * sin((t - begin) / wave * 6.283));
    while (now() - t < share * 0.1) x = sqrt(x + 1);
    usleep((useconds_t)((1 - share) * 1e5) + 1000);
  }
  return unused;
}

int main(int argc, char **argv) {
  size_t bytes = (size_t)(argc > 1 ? atoi(argv[1]) : 50) << 20;
  volatile char *held = malloc(bytes);  // volatile, or the compiler leaves it out
  for (size_t i = 0; held && i < bytes; i += 64) held[i] = (char)(i / 64 * 31 + 7);
  if (argc > 2) percent = atof(argv[2]);
  if (argc > 3) wave = atof(argv[3]);
  begin = now();
  for (int i = argc > 4 ? atoi(argv[4]) : 1; i > 1; i--) {
    pthread_t t;
    pthread_create(&t, NULL, work, NULL);
  }
  work(NULL);
}
