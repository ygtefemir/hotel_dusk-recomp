/* Shared between the generated C code and the Rust runtime.
 * Cpu must match the struct in src/lib.rs. */
#ifndef HD_RUNTIME_H
#define HD_RUNTIME_H

#include <stdint.h>

typedef struct {
    uint32_t r[16];
    uint8_t n, z, c, v; /* flags, each 0 or 1 */
} Cpu;

typedef struct Memory Memory;

/* Implemented in Rust. Addresses must be aligned to the access size. */
uint32_t mem_read8(Memory *mem, uint32_t addr);
uint32_t mem_read16(Memory *mem, uint32_t addr);
uint32_t mem_read32(Memory *mem, uint32_t addr);
void mem_write8(Memory *mem, uint32_t addr, uint32_t value);
void mem_write16(Memory *mem, uint32_t addr, uint32_t value);
void mem_write32(Memory *mem, uint32_t addr, uint32_t value);

static inline uint32_t ror(uint32_t value, uint32_t n) {
    n &= 31;
    return n ? value >> n | value << (32 - n) : value;
}

/* Arithmetic shift by 1-32. */
static inline uint32_t asr(uint32_t value, uint32_t n) {
    uint32_t sign = value >> 31 ? 0xffffffffu : 0;
    return n >= 32 ? sign : value >> n | (n ? sign << (32 - n) : 0);
}

/* Shifts by a register amount of 0-255; an amount of 0 keeps the carry. */
static inline uint32_t lsl_reg(uint32_t value, uint32_t n, uint8_t *carry) {
    if (n == 0) return value;
    *carry = n <= 32 ? value >> (32 - n) & 1 : 0;
    return n < 32 ? value << n : 0;
}

static inline uint32_t lsr_reg(uint32_t value, uint32_t n, uint8_t *carry) {
    if (n == 0) return value;
    *carry = n <= 32 ? value >> (n - 1) & 1 : 0;
    return n < 32 ? value >> n : 0;
}

static inline uint32_t asr_reg(uint32_t value, uint32_t n, uint8_t *carry) {
    if (n == 0) return value;
    *carry = n < 32 ? value >> (n - 1) & 1 : value >> 31;
    return asr(value, n);
}

static inline uint32_t ror_reg(uint32_t value, uint32_t n, uint8_t *carry) {
    if (n == 0) return value;
    *carry = value >> ((n - 1) & 31) & 1;
    return ror(value, n);
}

static inline void set_nz(Cpu *cpu, uint32_t value) {
    cpu->n = value >> 31;
    cpu->z = value == 0;
}

/* a + b + carry, setting all four flags. */
static inline uint32_t add_flags(Cpu *cpu, uint32_t a, uint32_t b, uint32_t carry) {
    uint64_t sum = (uint64_t)a + b + carry;
    uint32_t res = (uint32_t)sum;
    set_nz(cpu, res);
    cpu->c = (uint8_t)(sum >> 32);
    cpu->v = (~(a ^ b) & (a ^ res)) >> 31;
    return res;
}

/* Unaligned words are read from the aligned address and rotated. */
static inline uint32_t load32(Memory *mem, uint32_t addr) {
    return ror(mem_read32(mem, addr & ~3u), (addr & 3) * 8);
}

static inline uint32_t load16(Memory *mem, uint32_t addr) {
    return mem_read16(mem, addr & ~1u);
}

static inline void store32(Memory *mem, uint32_t addr, uint32_t value) {
    mem_write32(mem, addr & ~3u, value);
}

static inline void store16(Memory *mem, uint32_t addr, uint32_t value) {
    mem_write16(mem, addr & ~1u, value);
}

#endif
