// Die vorgebaute Skia-Bibliothek (skia-bindings) ist mit einem neueren NDK übersetzt als r28 und
// ruft std::__hash_memory auf. Neuere libc++ führt diese Funktion als eigenes Symbol, ältere
// rechnet denselben Hash (CityHash64) nur in den Headern. Hier wird sie nachgereicht, mit genau
// der Rechnung, die auch die neue libc++ dahinter hat.
#include <cstddef>
#include <functional>

namespace std {
inline namespace __ndk1 {

size_t __hash_memory(const void* p, size_t n) noexcept {
    return __murmur2_or_cityhash<size_t>()(p, n);
}

}  // namespace __ndk1
}  // namespace std
