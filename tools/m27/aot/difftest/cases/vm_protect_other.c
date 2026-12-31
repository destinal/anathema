// difftest: flags="-O1"
// Executable memory in ANOTHER task is no JIT of this program: the call must reach the system. lldb's debugserver writes a
// breakpoint into the program it debugs and makes the page executable again; refused, that program died on the page.
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <stdio.h>
int main(void) {
    volatile mach_port_t none = MACH_PORT_NULL, dead = MACH_PORT_DEAD;
    printf("no task r-x: %x\n", mach_vm_protect(none, 0x100000000, 1, 0, VM_PROT_READ | VM_PROT_EXECUTE));
    printf("dead task r-x: %x\n", mach_vm_protect(dead, 0x100000000, 1, 0, VM_PROT_READ | VM_PROT_EXECUTE));
    printf("no task r-x, vm_protect: %x\n", vm_protect(none, 0x100000000, 1, 0, VM_PROT_READ | VM_PROT_EXECUTE));
    printf("no task rw-: %x\n", mach_vm_protect(none, 0x100000000, 1, 0, VM_PROT_READ | VM_PROT_WRITE));
    return 0;
}
