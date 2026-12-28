; =============================================================================
; KairOS - boot stage 1 (boot sector, 512 bytes)
;
; The BIOS loads this sector at 0x7C00 and jumps to it in 16-bit real mode.
; Its only job is to read stage 2 from the following sectors and jump to it.
;
; Disk layout:
;   LBA 0        stage 1 (this file)
;   LBA 1..63    stage 2
;   LBA 64..     kernel (flat binary image)
;   LBA 4096..   file system
; =============================================================================

%define STAGE2_ADDR     0x7E00
%define STAGE2_SECTORS  63

bits 16
org 0x7C00

start:
    jmp short real_start
    nop
    ; Room for a BIOS parameter block. We do not use one, but some BIOSes
    ; patch this area when booting from USB; code placed here would be
    ; overwritten.
    times 0x5A - ($ - $$) db 0

real_start:
    jmp 0x0000:.norm            ; some BIOSes start with CS=0x07C0
.norm:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00              ; stack grows down from below our code
    sti
    cld
    mov [boot_drive], dl        ; BIOS passes the drive number in DL

    ; Does the BIOS support LBA reads (INT 13h extensions)?
    mov ah, 0x41
    mov bx, 0x55AA
    int 0x13
    jc  err_lba
    cmp bx, 0xAA55
    jne err_lba

    ; Read stage 2.
    mov si, dap
    mov ah, 0x42
    mov dl, [boot_drive]
    int 0x13
    jc  err_disk

    ; Sanity check: stage 2 starts with a signature.
    cmp dword [STAGE2_ADDR], 0x3253524B     ; "KRS2"
    jne err_sig

    mov dl, [boot_drive]
    jmp 0x0000:STAGE2_ADDR + 8  ; code starts after the header

err_lba:
    mov si, msg_lba
    jmp fail
err_disk:
    mov si, msg_disk
    jmp fail
err_sig:
    mov si, msg_sig
fail:
    call puts
    mov si, msg_halt
    call puts
.hang:
    hlt
    jmp .hang

; Print a zero-terminated string (DS:SI) through the BIOS.
puts:
    lodsb
    test al, al
    jz .done
    mov ah, 0x0E
    mov bx, 0x0007
    int 0x10
    jmp puts
.done:
    ret

boot_drive: db 0

align 4
dap:                            ; disk address packet for INT 13h AH=42h
    db 0x10                     ; packet size
    db 0
    dw STAGE2_SECTORS           ; sector count
    dw STAGE2_ADDR              ; buffer offset
    dw 0x0000                   ; buffer segment
    dq 1                        ; first sector (LBA)

msg_lba:  db "KairOS: BIOS has no LBA support", 0
msg_disk: db "KairOS: disk read error", 0
msg_sig:  db "KairOS: stage 2 is damaged", 0
msg_halt: db " - halted.", 13, 10, 0

; --- partition table -------------------------------------------------------
; Two entries: the boot area (loader and kernel) and the file system. The
; kernel does not read this table; it is here for picky BIOSes and for
; tools that inspect the disk. Sizes come from the build script.
times 0x1BE - ($ - $$) db 0
    db 0x80                     ; active
    db 0x00, 0x02, 0x00         ; CHS start
    db 0x7F                     ; type: custom (boot area)
    db 0xFE, 0xFF, 0xFF         ; CHS end
    dd 1                        ; LBA start
    dd FS_LBA - 1               ; sector count

    db 0x00
    db 0xFE, 0xFF, 0xFF
    db 0x7E                     ; type: custom (file system)
    db 0xFE, 0xFF, 0xFF
    dd FS_LBA
    dd IMAGE_SECTORS - FS_LBA
times 0x1FE - ($ - $$) db 0
    dw 0xAA55                   ; boot signature
