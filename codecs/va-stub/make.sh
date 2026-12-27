#!/bin/bash
# VA-API is how AMD and Intel cards read and write video on Linux. Linking its
# library would keep Kutforge from starting where it is not installed. So the
# codecs are linked against this stand-in, which looks for the system's own
# libva at the first call and says "no such card" when there is none.
# usage: make.sh prefix   (needs the headers of libva)
set -e; H=$(cd "$(dirname "$0")" && pwd); P=$1; mkdir -p "$P/lib/pkgconfig" "$P/stub"; cd "$P/stub"
names() { awk '{print $1}' "$H/names.txt"; }
{ echo '.text'; i=0
  while read -r f _; do
    # Straight to the real function once it is known; the first call asks `kf_va_find`.
    printf '.globl %s\n.hidden %s\n.type %s,@function\n%s:\n endbr64\n movq kf_va_table+%d(%%rip),%%r11\n testq %%r11,%%r11\n jz 1f\n jmpq *%%r11\n1: movl $%d,%%r11d\n jmp kf_va_slow\n.size %s,.-%s\n' $f $f $f $f $((i*8)) $i $f $f
    i=$((i+1))
  done < "$H/names.txt"
  cat <<'S'
kf_va_slow:
 pushq %rbp
 movq %rsp,%rbp
 pushq %rdi
 pushq %rsi
 pushq %rdx
 pushq %rcx
 pushq %r8
 pushq %r9
 movl %r11d,%edi
 call kf_va_find
 movq %rax,%r11
 popq %r9
 popq %r8
 popq %rcx
 popq %rdx
 popq %rsi
 popq %rdi
 popq %rbp
 jmpq *%r11
S
  echo '.section .note.GNU-stack,"",@progbits'; } > stub.S
{ echo 'static const char *const names[] = {'; while read -r f l; do echo "\"$f\","; done < "$H/names.txt"; echo '};'
  echo 'static const char in_drm[] = {'; while read -r f l; do [ "$l" = drm ] && echo '1,' || echo '0,'; done < "$H/names.txt"; echo '};'; } > names.h
cp "$H/find.c" .; ${CC:-gcc} -O2 -fPIC -fvisibility=hidden -I. -c find.c stub.S
rm -f "$P/lib/libva.a"; ar rcs "$P/lib/libva.a" find.o stub.o
for n in libva libva-drm; do printf 'Name: %s\nDescription: stand-in\nVersion: 1.13.0\nLibs: -L%s/lib -lva -ldl\nCflags: %s\n' $n "$P" "${VA_CFLAGS:-}" > "$P/lib/pkgconfig/$n.pc"; done
