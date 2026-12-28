; =============================================================================
; KairOS - boot stage 2
;
; Still runs in real mode, because BIOS services are only available there.
; In order:
;   1. enables the A20 line (access to memory above 1 MB),
;   2. fetches the memory map from the BIOS (E820),
;   3. loads the kernel at 1 MB,
;   4. copies the 8x16 font from the video card ROM,
;   5. sets a graphics mode with a linear framebuffer (VBE),
;   6. enters 32-bit protected mode and jumps to the kernel.
;
; The kernel receives a signature in EAX and the BootInfo address in EBX.
; =============================================================================

%ifndef KERNEL_SECTORS
  %error "KERNEL_SECTORS is not set (the build script defines it)"
%endif
%ifndef FORCE_TEXT
  %define FORCE_TEXT 0
%endif

%define STAGE2_SECTORS  63
%define KERNEL_LBA      64
%define KERNEL_ADDR     0x100000
%define DISK_BUF_SEG    0x1000          ; disk buffer at 0x10000
%define DISK_BUF_LIN    0x10000
%define CHUNK           32              ; sectors per read

; Low memory used by the boot loader:
%define FONT_ADDR       0x1000          ; 4096 bytes of font data
%define E820_ADDR       0x2000          ; up to 64 entries, 24 bytes each
%define E820_MAX        64
%define VBE_INFO        0x2800          ; 512 bytes
%define VBE_MODE        0x2A00          ; 256 bytes
%define BOOTINFO        0x2C00

; BootInfo fields (all 32-bit):
%define BI_MAGIC        0
%define BI_E820_ADDR    4
%define BI_E820_COUNT   8
%define BI_FONT         12
%define BI_FB_ADDR      16
%define BI_FB_PITCH     20
%define BI_FB_WIDTH     24
%define BI_FB_HEIGHT    28
%define BI_FB_BPP       32
%define BI_FB_RPOS      36
%define BI_FB_GPOS      40
%define BI_FB_BPOS      44
%define BI_BOOT_DRIVE   48
%define BI_KERNEL_SIZE  52
%define BI_VBE_MODE     56
%define BI_SIZE         64

bits 16
org 0x7E00

header:
    db "KRS2"
flags:
    dd FORCE_TEXT

entry:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00
    sti
    cld
    mov [boot_drive], dl

    ; Clear BootInfo and fill in what is already known.
    mov di, BOOTINFO
    mov cx, BI_SIZE / 2
    xor ax, ax
    rep stosw
    mov dword [BOOTINFO + BI_MAGIC], 0x3149424B         ; "KBI1"
    mov dword [BOOTINFO + BI_E820_ADDR], E820_ADDR
    movzx eax, byte [boot_drive]
    mov [BOOTINFO + BI_BOOT_DRIVE], eax
    mov dword [BOOTINFO + BI_KERNEL_SIZE], KERNEL_SECTORS * 512

    mov si, msg_banner
    call puts

    call enable_a20
    call read_e820
    call load_kernel
    call copy_font
    call setup_video

    ; --- enter protected mode ------------------------------------------------
    cli
    lgdt [gdt_desc]
    mov eax, cr0
    or  eax, 1
    mov cr0, eax
    jmp 0x08:pm_entry

; -----------------------------------------------------------------------------
; Fatal error: print the message at SI and stop.
; -----------------------------------------------------------------------------
fatal:
    push si
    mov si, msg_err
    call puts
    pop si
    call puts
.hang:
    hlt
    jmp .hang

putc:
    push bx
    mov ah, 0x0E
    mov bx, 0x0007
    int 0x10
    pop bx
    ret

puts:
    lodsb
    test al, al
    jz .done
    call putc
    jmp puts
.done:
    ret

; -----------------------------------------------------------------------------
; A20: three methods in turn, each followed by a check.
; -----------------------------------------------------------------------------
enable_a20:
    call a20_check
    jnz .ok
    mov ax, 0x2401              ; method 1: BIOS service
    int 0x15
    call a20_check
    jnz .ok
    in  al, 0x92                ; method 2: fast gate (port 0x92)
    or  al, 2
    and al, 0xFE
    out 0x92, al
    call a20_check
    jnz .ok
    call a20_kbc                ; method 3: keyboard controller
    call a20_check
    jnz .ok
    mov si, msg_a20
    jmp fatal
.ok:
    ret

; Returns ZF=0 when A20 is enabled. Compares the byte at 0000:0500 with
; the byte at FFFF:0510 - without A20 they are the same memory cell.
a20_check:
    push ds
    push es
    push si
    push di
    cli
    xor ax, ax
    mov ds, ax
    not ax
    mov es, ax
    mov si, 0x0500
    mov di, 0x0510
    mov al, [ds:si]
    push ax
    mov al, [es:di]
    push ax
    mov byte [ds:si], 0x00
    mov byte [es:di], 0xFF
    cmp byte [ds:si], 0xFF
    pop ax
    mov [es:di], al
    pop ax
    mov [ds:si], al
    mov ax, 0
    je .done
    mov ax, 1
.done:
    sti
    pop di
    pop si
    pop es
    pop ds
    test ax, ax
    ret

a20_kbc:
    cli
    call .wait_in
    mov al, 0xAD
    out 0x64, al
    call .wait_in
    mov al, 0xD0
    out 0x64, al
    call .wait_out
    in  al, 0x60
    push ax
    call .wait_in
    mov al, 0xD1
    out 0x64, al
    call .wait_in
    pop ax
    or  al, 2
    out 0x60, al
    call .wait_in
    mov al, 0xAE
    out 0x64, al
    call .wait_in
    sti
    ret
.wait_in:
    mov cx, 0xFFFF
.wi:
    in  al, 0x64
    test al, 2
    jz .wi_done
    loop .wi
.wi_done:
    ret
.wait_out:
    mov cx, 0xFFFF
.wo:
    in  al, 0x64
    test al, 1
    jnz .wo_done
    loop .wo
.wo_done:
    ret

; -----------------------------------------------------------------------------
; Memory map: INT 15h, EAX=E820h. 24-byte entries stored at E820_ADDR.
; -----------------------------------------------------------------------------
read_e820:
    mov di, E820_ADDR
    xor ebx, ebx
    xor bp, bp
.next:
    mov eax, 0xE820
    mov edx, 0x534D4150         ; "SMAP"
    mov ecx, 24
    mov dword [di + 20], 1
    int 0x15
    jc  .done
    cmp eax, 0x534D4150
    jne .done
    jcxz .skip
    mov eax, [di + 8]           ; skip zero-length entries
    or  eax, [di + 12]
    jz  .skip
    inc bp
    add di, 24
    cmp bp, E820_MAX
    jae .done
.skip:
    test ebx, ebx
    jnz .next
.done:
    mov [BOOTINFO + BI_E820_COUNT], bp
    test bp, bp
    jnz .ok
    mov si, msg_e820
    jmp fatal
.ok:
    ret

; -----------------------------------------------------------------------------
; Load the kernel at 1 MB. The BIOS can only read into low memory, so each
; chunk goes to a buffer first and is then copied up in unreal mode (real
; mode with 4 GB segment limits).
; -----------------------------------------------------------------------------
load_kernel:
    mov dword [k_lba], KERNEL_LBA
    mov dword [k_dest], KERNEL_ADDR
    mov word  [k_left], KERNEL_SECTORS
.loop:
    mov ax, [k_left]
    test ax, ax
    jz  .done
    cmp ax, CHUNK
    jbe .sized
    mov ax, CHUNK
.sized:
    mov [k_now], ax
    mov byte [k_tries], 3
.retry:
    mov ax, [k_now]
    mov [dap.count], ax
    mov word [dap.off], 0
    mov word [dap.seg], DISK_BUF_SEG
    mov eax, [k_lba]
    mov [dap.lba], eax
    mov dword [dap.lba + 4], 0
    mov si, dap
    mov ah, 0x42
    mov dl, [boot_drive]
    int 0x13
    jnc .read_ok
    xor ah, ah                  ; reset the drive and retry
    mov dl, [boot_drive]
    int 0x13
    dec byte [k_tries]
    jnz .retry
    mov si, msg_disk
    jmp fatal
.read_ok:
    call enter_unreal           ; the BIOS may have reset segment limits
    movzx ecx, word [k_now]
    shl ecx, 9
    mov esi, DISK_BUF_LIN
    mov edi, [k_dest]
    cld
    a32 rep movsb
    mov [k_dest], edi
    movzx eax, word [k_now]
    add [k_lba], eax
    sub [k_left], ax
    mov al, '.'
    call putc
    jmp .loop
.done:
    ret

enter_unreal:
    cli
    push ds
    push es
    lgdt [gdt_desc]
    mov eax, cr0
    or  al, 1
    mov cr0, eax
    jmp short .pm
.pm:
    mov bx, 0x10
    mov ds, bx
    mov es, bx
    and al, 0xFE
    mov cr0, eax
    pop es
    pop ds
    sti
    ret

; -----------------------------------------------------------------------------
; 8x16 font from the video card ROM (256 glyphs x 16 bytes).
; -----------------------------------------------------------------------------
copy_font:
    push ds
    push es
    mov ax, 0x1130
    mov bh, 0x06
    int 0x10                    ; ES:BP -> font
    push es
    pop ds
    mov si, bp
    xor ax, ax
    mov es, ax
    mov di, FONT_ADDR
    mov cx, 4096
    cld
    rep movsb
    pop es
    pop ds
    mov dword [BOOTINFO + BI_FONT], FONT_ADDR
    ret

; -----------------------------------------------------------------------------
; Graphics mode. Prefer 1024x768, then 800x600, then 640x480 (32 bits per
; pixel, 24 as a last resort). If that fails, or if Shift is held down,
; stay in 80x25 text mode.
; -----------------------------------------------------------------------------
setup_video:
    test dword [flags], 1
    jnz .text
    mov ah, 0x02                ; shift state: Shift forces text mode
    int 0x16
    test al, 0x03
    jnz .text

    xor ax, ax
    mov es, ax
    mov di, VBE_INFO
    mov dword [di], 0x32454256  ; "VBE2"
    mov ax, 0x4F00
    int 0x10
    cmp ax, 0x004F
    jne .text
    mov ax, [VBE_INFO + 4]
    mov [vbe_ver], ax
    mov ax, [VBE_INFO + 14]
    mov [list_off], ax
    mov ax, [VBE_INFO + 16]
    mov [list_seg], ax
    mov word [best_score], 0
    mov word [modes_left], 512
.next:
    dec word [modes_left]
    jz  .pick
    mov ax, [list_seg]
    mov fs, ax
    mov si, [list_off]
    mov cx, [fs:si]
    add word [list_off], 2
    cmp cx, 0xFFFF
    je  .pick
    mov [cur_mode], cx
    xor ax, ax
    mov es, ax
    mov di, VBE_MODE
    mov ax, 0x4F01
    int 0x10
    cmp ax, 0x004F
    jne .next
    mov ax, [VBE_MODE + 0]      ; attributes: supported + graphics + LFB
    and ax, 0x0091
    cmp ax, 0x0091
    jne .next
    mov al, [VBE_MODE + 27]     ; memory model: 6 = direct color, 4 = packed
    cmp al, 6
    je  .model_ok
    cmp al, 4
    jne .next
.model_ok:
    call score_mode
    cmp ax, [best_score]
    jbe .next
    mov [best_score], ax
    mov ax, [cur_mode]
    mov [best_mode], ax
    jmp .next

.pick:
    cmp word [best_score], 0
    je  .text
    xor ax, ax
    mov es, ax
    mov cx, [best_mode]
    mov di, VBE_MODE
    mov ax, 0x4F01
    int 0x10
    cmp ax, 0x004F
    jne .text
    mov bx, [best_mode]
    or  bx, 0x4000              ; bit 14: linear framebuffer
    mov ax, 0x4F02
    int 0x10
    cmp ax, 0x004F
    jne .text

    mov eax, [VBE_MODE + 40]
    mov [BOOTINFO + BI_FB_ADDR], eax
    movzx eax, word [VBE_MODE + 16]
    cmp word [vbe_ver], 0x0300
    jb  .pitch_ok
    movzx ebx, word [VBE_MODE + 50]
    test ebx, ebx
    jz  .pitch_ok
    mov eax, ebx
.pitch_ok:
    mov [BOOTINFO + BI_FB_PITCH], eax
    movzx eax, word [VBE_MODE + 18]
    mov [BOOTINFO + BI_FB_WIDTH], eax
    movzx eax, word [VBE_MODE + 20]
    mov [BOOTINFO + BI_FB_HEIGHT], eax
    movzx eax, byte [VBE_MODE + 25]
    mov [BOOTINFO + BI_FB_BPP], eax
    movzx eax, byte [VBE_MODE + 32]
    mov [BOOTINFO + BI_FB_RPOS], eax
    movzx eax, byte [VBE_MODE + 34]
    mov [BOOTINFO + BI_FB_GPOS], eax
    movzx eax, byte [VBE_MODE + 36]
    mov [BOOTINFO + BI_FB_BPOS], eax
    movzx eax, word [best_mode]
    mov [BOOTINFO + BI_VBE_MODE], eax
    ret

.text:
    mov dword [BOOTINFO + BI_FB_ADDR], 0
    mov ax, 0x0003              ; 80x25 text mode
    int 0x10
    ret

; Score the mode described at VBE_MODE. Result in AX (0 = unwanted).
score_mode:
    mov ax, [VBE_MODE + 18]
    mov bx, [VBE_MODE + 20]
    mov dl, [VBE_MODE + 25]
    cmp ax, 1024
    jne .try800
    cmp bx, 768
    jne .none
    mov di, 100
    jmp .bpp
.try800:
    cmp ax, 800
    jne .try640
    cmp bx, 600
    jne .none
    mov di, 80
    jmp .bpp
.try640:
    cmp ax, 640
    jne .none
    cmp bx, 480
    jne .none
    mov di, 60
.bpp:
    cmp dl, 32
    je  .ok
    cmp dl, 24
    jne .none
    sub di, 10
.ok:
    mov ax, di
    ret
.none:
    xor ax, ax
    ret

; -----------------------------------------------------------------------------
; Protected mode, 32 bits: set up segments and jump to the kernel.
; -----------------------------------------------------------------------------
bits 32
pm_entry:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    mov esp, 0x7C00
    mov eax, 0x534F524B         ; "KROS"
    mov ebx, BOOTINFO
    mov ecx, KERNEL_ADDR
    jmp ecx

; -----------------------------------------------------------------------------
; Data
; -----------------------------------------------------------------------------
align 8
gdt:
    dq 0
    dq 0x00CF9A000000FFFF       ; 0x08: code, 32-bit, 0..4 GB
    dq 0x00CF92000000FFFF       ; 0x10: data, 32-bit, 0..4 GB
gdt_desc:
    dw $ - gdt - 1
    dd gdt

align 4
dap:
    db 0x10
    db 0
.count: dw 0
.off:   dw 0
.seg:   dw DISK_BUF_SEG
.lba:   dq 0

k_lba:      dd 0
k_dest:     dd 0
k_left:     dw 0
k_now:      dw 0
k_tries:    db 0
boot_drive: db 0

vbe_ver:    dw 0
list_off:   dw 0
list_seg:   dw 0
cur_mode:   dw 0
best_mode:  dw 0
best_score: dw 0
modes_left: dw 0

msg_banner: db "KairOS: loading kernel ", 0
msg_err:    db 13, 10, "KairOS - error: ", 0
msg_a20:    db "cannot enable the A20 line", 0
msg_e820:   db "BIOS provided no memory map", 0
msg_disk:   db "disk read error", 0

times STAGE2_SECTORS * 512 - ($ - $$) db 0
