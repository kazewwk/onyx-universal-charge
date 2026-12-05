ifndef TARGET_COMPILE
    $(error TARGET_COMPILE not set)
endif
ifndef KP_DIR
    $(error KP_DIR not set)
endif

CC := $(TARGET_COMPILE)gcc

# SDK demo include layout and relocatable GCC link. The SDK kernel Makefile
# uses gnu11, -nostdinc, -mgeneral-regs-only and reserves x18 on ARM64.
INCLUDE_DIRS := . include patch/include linux/include linux/arch/arm64/include linux/tools/arch/arm64/include
INCLUDE_FLAGS := $(foreach dir,$(INCLUDE_DIRS),-I"$(KP_DIR)/kernel/$(dir)")
KPM_CFLAGS := -O2 -Wall -std=gnu11 -nostdinc -ffreestanding -fno-builtin \
	-fno-pic -fno-pie -fno-stack-protector -fno-unwind-tables \
	-fno-asynchronous-unwind-tables -mgeneral-regs-only -ffixed-x18 -mno-outline-atomics

.PHONY: all clean
all: ouc.kpm

ouc.kpm: ouc.o
	$(CC) -r -nostdlib -no-pie -o $@ $^

ouc.o: ouc.c ouc-control.h ouc-mca.h ouc-qc3b.h
	$(CC) $(CFLAGS) $(KPM_CFLAGS) $(INCLUDE_FLAGS) -c -o $@ $<

clean:
	rm -f ouc.o ouc.kpm
