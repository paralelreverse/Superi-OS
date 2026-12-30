#pragma once
#define INFINITY __builtin_inff()
#define NAN __builtin_nanf("")
#define isnan(x) __builtin_isnan(x)
#define signbit(x) __builtin_signbit(x)
double fabs(double); double log(double); double pow(double, double); double floor(double); double ceil(double); double sqrt(double); double exp(double);
