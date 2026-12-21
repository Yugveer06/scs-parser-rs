#include "city.h"

extern "C" {
    uint64_t CityHash64_c(const char *buf, size_t len) {
        return CityHash64(buf, len);
    }
}
