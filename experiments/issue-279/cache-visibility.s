; SPDX-License-Identifier: MIT
; License text: ../../tests/fixtures/LICENSE.
; Shared uncached mailbox at 06003000. Both reset vectors use this entry.
; Phase/ack handshakes make the result independent of scheduler timing.
.section 0200
load 0x26003000,r10
mov.l @r10,r0
tst #255,r0
bf.l slave
mov #1,r0
mov.l r0,@r10
load 0x26004000,r1
load 0xe8017802,r0
mov.l r0,@r1
load 0x00090009,r0
add #4,r1
mov.l r0,@r1
add #4,r1
mov.l r0,@r1
add #4,r1
mov.l r0,@r1
add #4,r1
load 0x000b7804,r0
mov.l r0,@r1
load 0xfffffe92,r11
mov #1,r0
mov.b r0,@r11
load 0x06004000,r12
load 0x20100063,r1
mov #1,r0
mov.b r0,@r1
load 0x2010001f,r1
mov #2,r0
mov.b r0,@r1
load 0x26003004,r9
load 0x26003008,r7
mov #64,r14
master_warm:
jsr @r12
nop
dt r14
bf master_warm
mov.l r8,@r7
add #4,r7
wait1:
mov.l @r9,r0
tst #255,r0
bt wait1
; Master write-through changes its own I-cache line only.
load 0xe8057802,r0
mov.l r0,@r12
mov #64,r14
master_changed:
jsr @r12
nop
dt r14
bf master_changed
mov.l r8,@r7
add #4,r7
; On-chip DMA writes the entire first longword through an uncached bus master.
load 0x26004080,r1
load 0xe8097802,r0
mov.l r0,@r1
load 0xffffff80,r1
load 0x26004080,r0
mov.l r0,@r1
add #4,r1
mov.l r12,@r1
add #4,r1
mov #1,r0
mov.l r0,@r1
add #4,r1
load 0x5a01,r0
mov.l r0,@r1
load 0xffffffb0,r2
mov #1,r0
mov.l r0,@r2
dma_wait:
mov.l @r1,r0
tst #2,r0
bt dma_wait
load 0x26004000,r1
mov.l @r1,r0
mov.l r0,@r7
add #4,r7
jsr @r12
nop
mov.l r8,@r7
add #4,r7
mov #2,r0
mov.l r0,@r10
wait2:
mov.l @r9,r0
mov #2,r1
cmp/eq r1,r0
bf wait2
mov #0x11,r0
mov.b r0,@r11
mov #64,r14
master_purged:
jsr @r12
nop
dt r14
bf master_purged
mov.l r8,@r7
add #4,r7
mov #3,r0
mov.l r0,@r10
wait3:
mov.l @r9,r0
mov #3,r1
cmp/eq r1,r0
bf wait3
; A store changes the second word of its already fetched longword.
load 0x26004100,r1
load 0x2101e903,r0
mov.l r0,@r1
add #4,r1
load 0x79040009,r0
mov.l r0,@r1
add #4,r1
load 0x000b0009,r0
mov.l r0,@r1
load 0x06004100,r12
load 0x06004102,r1
load 0xe903,r0
mov #64,r14
warm_retained:
jsr @r12
nop
dt r14
bf warm_retained
load 0xe90b,r0
jsr @r12
nop
mov.l r9,@r7
add #4,r7
jsr @r12
nop
mov.l r9,@r7
add #4,r7
mov #0,r13
trapa #32
mov.l r13,@r7
add #4,r7
; Move the debugger boundary into the now-hot retained-word entry.
mov #64,r14
rewarm_retained:
jsr @r12
nop
dt r14
bf rewarm_retained
load 0xffffff40,r2
load 0x06004102,r3
mov.l r3,@r2
load 0xffffff48,r2
mov #0x56,r3
mov.w r3,@r2
load 0xffffff78,r2
load 0x1000,r3
mov.w r3,@r2
mov.w @r2,r3
mov #0,r3
ldc r3,sr
nop
mov #-3,r9
jsr @r12
nop
load 0x600d,r0
mov.l r0,@r7
sleep
bra dead
nop
dead:
sleep
bra dead
nop

slave:
load 0x060FE000,r15
load 0xfffffe92,r11
mov #1,r0
mov.b r0,@r11
load 0x06004000,r12
load 0x26003004,r9
load 0x26003030,r7
mov #64,r14
slave_warm:
jsr @r12
nop
dt r14
bf slave_warm
mov.l r8,@r7
add #4,r7
mov #1,r0
mov.l r0,@r9
slave_wait2:
mov.l @r10,r0
mov #2,r1
cmp/eq r1,r0
bf slave_wait2
jsr @r12
nop
mov.l r8,@r7
add #4,r7
mov #2,r0
mov.l r0,@r9
slave_wait3:
mov.l @r10,r0
mov #3,r1
cmp/eq r1,r0
bf slave_wait3
mov #0x11,r0
mov.b r0,@r11
mov #64,r14
slave_purged:
jsr @r12
nop
dt r14
bf slave_purged
mov.l r8,@r7
mov #3,r0
mov.l r0,@r9
sleep
bra slave
nop

.section 1800
add #5,r13
rte
add #1,r13

.section 1900
load 0x2600303c,r2
mov.l r9,@r2
load 0xffffff48,r2
mov #0,r3
mov.w r3,@r2
mov.w @r2,r3
rte
nop
