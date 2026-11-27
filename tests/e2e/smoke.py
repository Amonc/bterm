import subprocess, sys
sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Session, bterm, BTERM

def decode(s):
    return subprocess.run([BTERM, "decode"], input=s.encode(), capture_output=True).stdout.decode()

s = bterm("--", "printf", r"hello\nবাংলা ক্ষ স্ত্রী\nbye\n", rows=10, cols=40, prefill=b"old line 1\r\nold line 2\r\n")
code = s.wait()
print("exit code:", code)
for i, l in enumerate(s.lines()):
    print(f"{i:2}|{l}|", "   decoded:" , decode(l) if any(ord(c) > 0xFFFFF for c in l) else "")
print("cursor:", s.cursor())
print("raw bytes (first 400):", bytes(s.raw[:400]))
