#!/system/bin/sh
# Run as root on the tablet (Android). Boots the recovery partition ONCE: asks the kernel directly, so only the
# boot-mode register is set and Android's init never writes "boot-recovery" to misc. If the test kernel in recovery
# dies, the next (forced) restart is a normal Android boot. Needs python3 from the Alpine chroot for the syscall.
# shortcut: bypasses Android's own shutdown, so sync, stop the framework and remount read-only by hand first.
# The sync of everything comes BEFORE `stop`: after it the storage service behind Android's FUSE mounts is dead,
# and a global sync (also sysrq s) can then wait on those mounts forever (seen once, 2026-12-24: stuck 10 minutes
# in sync_inodes_sb with nothing dirty). After `stop` only the data partition is synced, by itself.
sync
stop
sleep 3
# syncfs (267 on arm64) on the chroot's /, which is on Android's data partition
chroot /data/linux/alpine /usr/bin/python3 -c '
import ctypes, os
print("syncfs data:", ctypes.CDLL(None).syscall(ctypes.c_long(267), ctypes.c_int(os.open("/", os.O_RDONLY))))'
echo u > /proc/sysrq-trigger
sleep 3
# reboot(LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2, LINUX_REBOOT_CMD_RESTART2, "recovery"); 142 = __NR_reboot on arm64
chroot /data/linux/alpine /usr/bin/python3 -c '
import ctypes
c = ctypes.CDLL(None, use_errno=True)
c.syscall(ctypes.c_long(142), ctypes.c_ulong(0xfee1dead), ctypes.c_ulong(672274793), ctypes.c_ulong(0xa1b2c3d4), ctypes.c_char_p(b"recovery"))
print("reboot syscall returned, errno", ctypes.get_errno())'
start
