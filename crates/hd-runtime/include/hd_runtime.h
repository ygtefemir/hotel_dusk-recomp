/* Shared between the generated C code and the Rust runtime.
 * Cpu must match the struct in src/lib.rs. */
#ifndef HD_RUNTIME_H
#define HD_RUNTIME_H

#include <stdint.h>

typedef struct {
    uint32_t r[16];
    uint8_t n, z, c, v, q; /* flags, each 0 or 1 */
    int32_t budget; /* instructions left until tick() is due */
    /* more fields follow that only Rust uses */
} Cpu;

typedef struct Memory Memory;

/* The generated code is linked with the runtime, or with HD_LIBRARY it becomes
 * a library that the program loads. A library cannot see the functions of the
 * program: it has pointers with the same names, defined in hd_library.c, which
 * the program fills in. */
#ifndef HD_LIBRARY
#define IMPORT(type, name, args) type name args;
#elif !defined(HD_DEFINE)
#define IMPORT(type, name, args) extern type (*name) args;
#else
#define IMPORT(type, name, args) __declspec(dllexport) type (*name) args;
#endif

/* Implemented in Rust. Addresses must be aligned to the access size. */
IMPORT(uint32_t, mem_read8, (Memory *mem, uint32_t addr))
IMPORT(uint32_t, mem_read16, (Memory *mem, uint32_t addr))
IMPORT(uint32_t, mem_read32, (Memory *mem, uint32_t addr))
IMPORT(void, mem_write8, (Memory *mem, uint32_t addr, uint32_t value))
IMPORT(void, mem_write16, (Memory *mem, uint32_t addr, uint32_t value))
IMPORT(void, mem_write32, (Memory *mem, uint32_t addr, uint32_t value))

/* Runs the function at a game address. LR must already be set. */
IMPORT(void, call_indirect, (Cpu *cpu, Memory *mem, uint32_t addr))

/* Stops the program: a call did not return to the instruction after it. */
IMPORT(void, bad_return, (uint32_t expected, uint32_t actual))

/* Stops the program: a jump table has no case for the index. */
IMPORT(void, bad_jump, (uint32_t addr))

/* Called when the budget is used up: lets time pass in the hardware. */
IMPORT(void, tick, (Cpu *cpu, Memory *mem))

/* Status registers; the 4 bits of `fields` select the bytes to write. */
IMPORT(uint32_t, read_psr, (const Cpu *cpu, uint32_t spsr))
IMPORT(void, write_psr, (Cpu *cpu, uint32_t spsr, uint32_t fields, uint32_t value))

/* R13 or R14 of user mode, whatever the current mode is. */
IMPORT(uint32_t *, user_register, (Cpu *cpu, uint32_t n))

/* Take the place of the game functions that switch between threads. */
IMPORT(void, save_context, (Cpu *cpu, Memory *mem))
IMPORT(void, load_context, (Cpu *cpu, Memory *mem))

/* Called when the game starts an overlay, so that its functions are found. */
IMPORT(void, overlay_started, (const Cpu *cpu, Memory *mem))

/* Called before the game places the camera of a 3D scene. */
IMPORT(void, camera_placed, (Cpu *cpu, const Memory *mem))

/* Called when the game makes a process, when a puzzle begins, and after the
 * uppermost process did its work for a picture. */
IMPORT(void, process_made, (const Cpu *cpu, Memory *mem))
IMPORT(void, puzzle_opened, (const Cpu *cpu, Memory *mem))
IMPORT(void, process_ran, (Cpu *cpu, Memory *mem))

/* Called before the game fills a box with text. */
IMPORT(void, box_filled, (const Cpu *cpu, Memory *mem))

/* System control coprocessor. */
IMPORT(uint32_t, cp15_read, (Memory *mem, uint32_t crn, uint32_t crm, uint32_t op2))
IMPORT(void, cp15_write, (Cpu *cpu, Memory *mem, uint32_t crn, uint32_t crm, uint32_t op2, uint32_t value))

/* SWI: runs a function of the BIOS. */
IMPORT(void, bios_call, (Cpu *cpu, Memory *mem, uint32_t number))

/* Stops the program: the function needs something hd-recomp cannot translate. */
IMPORT(void, untranslated, (uint32_t addr))

/* The functions entered most recently, for error reports. */
#define TRACE_SIZE 32
#ifndef HD_LIBRARY
extern uint32_t hd_trace[TRACE_SIZE];
extern uint32_t hd_trace_count[1];
#elif !defined(HD_DEFINE)
extern uint32_t *hd_trace;
extern uint32_t *hd_trace_count;
#endif

/* A translated function. Must match the struct in src/dispatch.rs. */
typedef struct {
    int32_t overlay; /* -1 for code that is always loaded */
    uint32_t address; /* odd for Thumb functions */
    void (*run)(Cpu *cpu, Memory *mem);
} Function;

/* Defined by the generated code, sorted by address. */
extern const Function hd_functions[];
extern const uint32_t hd_function_count;

/* Every translated function leaves the address it returned to in R15. */
static inline void check_return(const Cpu *cpu, uint32_t expected) {
    if (cpu->r[15] != expected) bad_return(expected, cpu->r[15]);
}

/* Accounts for roughly this many instructions. */
static inline void spend(Cpu *cpu, Memory *mem, int32_t instructions) {
    cpu->budget -= instructions;
    if (cpu->budget < 0) tick(cpu, mem);
}

/* First statement of every translated function. */
static inline void enter(Cpu *cpu, Memory *mem, uint32_t addr) {
    hd_trace[(*hd_trace_count)++ % TRACE_SIZE] = addr;
    spend(cpu, mem, 8);
}

/* Number of zero bits above the highest set bit. */
static inline uint32_t clz(uint32_t value) {
    uint32_t n = 32;
    while (value) {
        value >>= 1;
        n--;
    }
    return n;
}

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

/* a + b, setting the sticky Q flag if the signed result overflows. */
static inline uint32_t add_q(Cpu *cpu, uint32_t a, uint32_t b) {
    uint32_t res = a + b;
    cpu->q |= (~(a ^ b) & (a ^ res)) >> 31;
    return res;
}

/* Signed halves of a register, for the 16-bit multiplies. */
static inline int32_t bottom(uint32_t value) {
    return (int16_t)value;
}

static inline int32_t top(uint32_t value) {
    return (int16_t)(value >> 16);
}

static inline uint64_t mul_unsigned(uint32_t a, uint32_t b) {
    return (uint64_t)a * b;
}

static inline uint64_t mul_signed(uint32_t a, uint32_t b) {
    return (uint64_t)((int64_t)(int32_t)a * (int32_t)b);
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
