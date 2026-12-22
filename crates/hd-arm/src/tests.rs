use crate::{decode, decode_thumb};

const ADDR : u32 = 0x0200_0000;

fn text(word : u32) -> String {
    decode(ADDR, word).map_or("-".to_string(), |i| i.to_string())
}

#[test]
fn decodes_every_instruction_family() {
    let cases = [
        // Data processing: immediates, shifts and the special shift amounts
        (0xE3A0_C301, "mov r12, #0x4000000"),
        (0xE282_1001, "add r1, r2, #0x1"),
        (0xE050_1002, "subs r1, r0, r2"),
        (0x0350_003D, "cmpeq r0, #0x3d"),
        (0x03E0_0025, "mvneq r0, #0x25"),
        (0xE1A0_0001, "mov r0, r1"),
        (0xE1A0_0021, "mov r0, r1, lsr #32"),
        (0xE1A0_0041, "mov r0, r1, asr #32"),
        (0xE1A0_0061, "mov r0, r1, rrx"),
        (0xE081_0312, "add r0, r1, r2, lsl r3"),
        // Multiplies
        (0xE000_0291, "mul r0, r1, r2"),
        (0xE020_3291, "mla r0, r1, r2, r3"),
        (0xE081_0392, "umull r0, r1, r2, r3"),
        (0xE0F1_0392, "smlals r0, r1, r2, r3"),
        (0xE160_02A1, "smultb r0, r1, r2"),
        (0xE100_32C1, "smlabt r0, r1, r2, r3"),
        (0xE120_02E1, "smulwt r0, r1, r2"),
        (0xE120_3281, "smlawb r0, r1, r2, r3"),
        (0xE141_0382, "smlalbb r0, r1, r2, r3"),
        (0xE102_0051, "qadd r0, r1, r2"),
        (0xE162_0051, "qdsub r0, r1, r2"),
        (0xE16F_0F11, "clz r0, r1"),
        // Single transfers
        (0xE591_0004, "ldr r0, [r1, #0x4]"),
        (0xE511_0004, "ldr r0, [r1, #-0x4]"),
        (0xE5E1_0001, "strb r0, [r1, #0x1]!"),
        (0xE4D1_0001, "ldrb r0, [r1], #0x1"),
        (0xE4B1_0004, "ldrt r0, [r1], #0x4"),
        (0xE791_0102, "ldr r0, [r1, r2, lsl #2]"),
        (0xE1D1_00D0, "ldrsb r0, [r1]"),
        (0x01D1_00D1, "ldrsbeq r0, [r1, #0x1]"),
        (0xE151_01B2, "ldrh r0, [r1, #-0x12]"),
        (0xE181_00B2, "strh r0, [r1, r2]"),
        (0xE1C1_00D8, "ldrd r0, r1, [r1, #0x8]"),
        (0xE1C2_00F0, "strd r0, r1, [r2]"),
        (0xE102_0091, "swp r0, r1, [r2]"),
        // Block transfers
        (0xE92D_4010, "stmdb sp!, {r4, lr}"),
        (0xE8BD_8010, "ldmia sp!, {r4, pc}"),
        (0xE8D0_8001, "ldmia r0, {r0, pc} ^"),
        // Branches: target is relative to the instruction plus 8
        (0xEAFF_FFFE, "b #0x2000000"),
        (0x1B00_0001, "blne #0x200000c"),
        (0xFB00_0000, "blx #0x200000a"),
        (0xE12F_FF1E, "bx lr"),
        (0xE12F_FF33, "blx r3"),
        // System
        (0xE10F_0000, "mrs r0, cpsr"),
        (0xE121_F000, "msr cpsr_c, r0"),
        (0xE328_F102, "msr cpsr_f, #0x80000000"),
        (0xEE11_0F10, "mrc p15, #0, r0, c1, c0, #0"),
        (0xEF06_0000, "svc #0x60000"),
        (0xF5D0_F020, "pld [r0, #0x20]"),
        (0xE120_0070, "bkpt #0x0"),
    ];
    for (word, expected) in cases {
        assert_eq!(text(word), expected, "{word:#010x}");
    }
}

#[test]
fn rejects_words_that_are_not_armv5te_instructions() {
    let cases = [
        0xE7F0_00F0, // undefined instruction space
        0xE300_0000, // MOVW, added in ARMv7
        0xE1A1_0000, // MOV with a non-zero unused field
        0xE8BD_0000, // LDM with an empty register list
        0xE1C1_10D0, // LDRD into an odd register
        0x0120_0070, // BKPT with a condition
    ];
    for word in cases {
        assert_eq!(text(word), "-", "{word:#010x}");
    }
}

#[test]
fn decodes_thumb_formats_used_by_the_game() {
    let cases = [
        (0x031B, "movs r3, r3, lsl #12"),
        (0x0808, "movs r0, r1, lsr #32"),
        (0x1D00, "adds r0, r0, #0x4"),
        (0x1A53, "subs r3, r2, r1"),
        (0x2301, "movs r3, #0x1"),
        (0x3008, "adds r0, r0, #0x8"),
        (0x4249, "rsbs r1, r1, #0x0"),
        (0x4770, "bx lr"),
        (0x6142, "str r2, [r0, #0x14]"),
        (0xC006, "stmia r0!, {r1, r2}"),
        (0xC901, "ldmia r1!, {r0}"),
        (0xC902, "ldmia r1, {r1}"),
        (0xDF0B, "svc #0xb"),
        // Known to Thumb, but not to this decoder
        (0x4351, "-"),
        (0xC000, "-"),
        (0xD0FE, "-"),
        (0xF000, "-"),
    ];
    for (half, expected) in cases {
        let actual = decode_thumb(half).map_or("-".to_string(), |i| i.to_string());
        assert_eq!(actual, expected, "{half:#06x}");
    }
}
