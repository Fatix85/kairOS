/* KairOS kernel memory layout. The boot loader places the image at 1 MB. */
ENTRY(_start)

SECTIONS
{
    . = 0x100000;
    __kernel_start = .;

    .text : {
        KEEP(*(.text.boot))
        *(.text .text.*)
    }

    .rodata : ALIGN(16) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(16) {
        *(.data .data.*)
    }
    __image_end = .;

    .bss : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4096);
        __stack_guard = .;      /* unmapped page: catches stack overflow */
        . += 0x1000;
        __stack_bottom = .;
        . += 0x10000;           /* 64 KB boot stack */
        __stack_top = .;
        __bss_end = .;
    }
    __kernel_end = .;

    /DISCARD/ : {
        *(.eh_frame*)
        *(.comment)
        *(.note*)
    }
}
