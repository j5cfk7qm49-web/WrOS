"""A laptop lid for the VM tests: an input device whose switch follows the 0 or 1 in a file."""
import fcntl
import os
import struct
import sys
import time

EV_SYN, EV_SW, SW_LID = 0, 5, 0
UI_SET_EVBIT, UI_SET_SWBIT, UI_DEV_CREATE = 0x40045564, 0x4004556D, 0x5501
BUS_HOST = 0x19

device = os.open('/dev/uinput', os.O_WRONLY)
fcntl.ioctl(device, UI_SET_EVBIT, EV_SW)
fcntl.ioctl(device, UI_SET_SWBIT, SW_LID)
os.write(device, struct.pack('80sHHHHI256i', b'WrOS test lid', BUS_HOST, 0, 5, 0, 0, *[0] * 256))
fcntl.ioctl(device, UI_DEV_CREATE)
before = 0
while True:
    with open(sys.argv[1]) as state:
        now = state.read().strip()
    if now in ('0', '1') and int(now) != before:
        before = int(now)
        os.write(device, struct.pack('llHHi', 0, 0, EV_SW, SW_LID, before))
        os.write(device, struct.pack('llHHi', 0, 0, EV_SYN, 0, 0))
    time.sleep(0.1)
