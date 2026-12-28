/* Memory layout of a KairOS user program. Programs are loaded at 1 GB. */
ENTRY(_start)

SECTIONS
{
    . = 0x40000000;

    .header : {
        KEEP(*(.header))
    }

    .text : {
        *(.text .text.*)
    }

    .rodata : ALIGN(4) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(4) {
        *(.data .data.*)
    }
    __image_end = .;

    .bss : ALIGN(4) {
        *(.bss .bss.*)
        *(COMMON)
    }
    __bss_end = .;

    /DISCARD/ : {
        *(.eh_frame*)
        *(.comment)
        *(.note*)
    }
}
