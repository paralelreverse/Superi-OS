#pragma once
#include <stddef.h>
void *malloc(size_t); void free(void *); void *realloc(void *, size_t); int atoi(const char *); void qsort(void *, size_t, size_t, int (*)(const void *, const void *)); void abort(void); int abs(int);
