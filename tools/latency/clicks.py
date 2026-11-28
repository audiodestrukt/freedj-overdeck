"""A click train: a 2 ms 2 kHz burst every 25 ms, 60 s, 48 kHz stereo.
python3 clicks.py OUT.wav"""
import sys, wave, numpy as np
sr = 48000; n = sr * 60
x = np.zeros(n); b = int(0.002 * sr)
for k in range(0, n, int(0.025 * sr)):
    x[k:k + b] += 0.5 * np.sin(2 * np.pi * 2000 * np.arange(b) / sr)
y = (np.stack([x, x], 1) * 32767).astype('<i2')
w = wave.open(sys.argv[1], 'wb'); w.setnchannels(2); w.setsampwidth(2); w.setframerate(sr); w.writeframes(y.tobytes()); w.close()
