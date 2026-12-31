#!/usr/bin/env python3
"""
iem-tracker.py — Realtime Head Tracking for KZ Castor DSP

Uses the webcam and MediaPipe Face Mesh to estimate head yaw.
Connects to the iem-dspd Unix Domain Socket and sends fast-path
`SetHeadYaw` IPC commands.

Requirements:
    pip install -r requirements.txt
"""

import json
import math
import os
import select
import socket
import struct
import sys
from pathlib import Path

# Must match `socket_path()` in iem-common/src/lib.rs.
SOCKET_PATH = os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "iem-dspd.sock")
MODEL_PATH = Path(__file__).resolve().parent / "face_landmarker.task"
MAX_REPLY = 1024 * 1024
MAX_FAILED_FRAMES = 100

def connect_ipc():
    try:
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.connect(SOCKET_PATH)
        return sock
    except Exception as e:
        print(f"Failed to connect to {SOCKET_PATH}: {e}")
        return None

def recv_exact(sock, size):
    data = b""
    while len(data) < size:
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise ConnectionError("daemon closed the connection")
        data += chunk
    return data

def send_yaw(sock, yaw_deg):
    payload = json.dumps({"cmd": "set_head_yaw", "yaw_deg": yaw_deg}).encode("utf-8")
    try:
        sock.sendall(struct.pack("<I", len(payload)) + payload)
        size = struct.unpack("<I", recv_exact(sock, 4))[0]
        if size > MAX_REPLY:
            raise ConnectionError(f"oversized reply ({size} bytes)")
        reply = json.loads(recv_exact(sock, size))
    except (OSError, ValueError) as e:
        print(f"IPC Error: {e}")
        return False
    if reply.get("resp") != "ok":
        print(f"Daemon rejected the update: {reply}")
    return True

def yaw_from_matrix(matrix):
    """Head yaw in degrees from a 4x4 (or 3x3) facial transformation matrix."""
    return math.degrees(math.atan2(-matrix[2][0], math.hypot(matrix[0][0], matrix[1][0])))

def main():
    sock = connect_ipc()
    if not sock:
        sys.exit(1)

    print("Connected to iem-dspd. Starting webcam...")
    
    import cv2
    import mediapipe as mp
    from mediapipe.tasks import python
    from mediapipe.tasks.python import vision
    
    # Load the new tasks API model
    base_options = python.BaseOptions(model_asset_path=str(MODEL_PATH))
    options = vision.FaceLandmarkerOptions(
        base_options=base_options,
        output_facial_transformation_matrixes=True,
        num_faces=1)
    
    detector = vision.FaceLandmarker.create_from_options(options)

    cap = cv2.VideoCapture(0)
    if not cap.isOpened():
        print("Error: Could not open webcam.")
        sys.exit(1)

    print("Webcam active. Tracking head yaw.")
    print("Keep this terminal focused. Press 'C' + Enter to center. Press Ctrl+C to exit.")

    # Simple EMA filter to smooth yaw
    smoothed_yaw = 0.0
    alpha = 0.4 # Smoothing factor
    center_offset = 0.0

    failed_frames = 0

    while cap.isOpened():
        success, image = cap.read()
        if not success:
            failed_frames += 1
            if failed_frames >= MAX_FAILED_FRAMES:
                print("Error: The webcam stopped sending frames.")
                break
            continue
        failed_frames = 0

        # MediaPipe tasks needs an mp.Image
        image = cv2.cvtColor(cv2.flip(image, 1), cv2.COLOR_BGR2RGB)
        mp_image = mp.Image(image_format=mp.ImageFormat.SRGB, data=image)
        
        detection_result = detector.detect(mp_image)

        if detection_result.facial_transformation_matrixes and len(detection_result.facial_transformation_matrixes) > 0:
            matrix = detection_result.facial_transformation_matrixes[0]
            yaw_deg = yaw_from_matrix(matrix)
            yaw_deg = yaw_deg * 1.5 # Amplify slightly for effect
            yaw_deg -= center_offset

            # Smooth the yaw
            smoothed_yaw = alpha * yaw_deg + (1 - alpha) * smoothed_yaw
        else:
            # If face lost, slowly return to center
            smoothed_yaw = smoothed_yaw * 0.9

        if not send_yaw(sock, smoothed_yaw):
            print("Lost connection to daemon. Reconnecting...")
            sock.close()
            sock = connect_ipc()
            if not sock:
                sys.exit(1)

        # Draw a visual indicator of the yaw angle on the image
        output_image = cv2.cvtColor(image, cv2.COLOR_RGB2BGR)
        cv2.putText(output_image, f"Yaw: {int(smoothed_yaw)} deg", (20, 40), 
                    cv2.FONT_HERSHEY_SIMPLEX, 1, (0, 255, 0), 2)
        cv2.putText(output_image, "Press 'c' in terminal to center", (20, 80), 
                    cv2.FONT_HERSHEY_SIMPLEX, 0.6, (200, 200, 200), 1)
        
        cv2.imshow('KZ Spatial Tracker', output_image)
        if cv2.waitKey(5) & 0xFF == 27: # Press ESC to close window
            break

        # Check for non-blocking console input to re-center
        dr, dw, de = select.select([sys.stdin], [], [], 0.0)
        if dr:
            char = sys.stdin.read(1)
            if char.lower() == 'c':
                center_offset += smoothed_yaw
                smoothed_yaw = 0.0
                print(f"\n[Centered] New offset: {center_offset:.2f}")

    cap.release()
    cv2.destroyAllWindows()

if __name__ == "__main__":
    main()
