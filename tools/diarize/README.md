# Diarize sidecar (post-ASR pyannote)

Opt-in speaker labels for **any** ASR language (Russian, Ukrainian, …) without forcing English.

## Setup (Windows + CUDA)

```powershell
cd D:\Projects\v2t\tools\diarize
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install --upgrade pip
.\.venv\Scripts\python.exe -m pip install torch==2.6.0+cu124 torchaudio==2.6.0+cu124 --index-url https://download.pytorch.org/whl/cu124
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
```

You can reuse the spike venv at `spikes/diarize-pyannote-20260725\.venv` if it already works.

## Hugging Face

See the [Hugging Face setup guide](../../README.md#hugging-face-setup-for-pyannote-speaker-labels) for the account, token, model access, and v2t settings.

## v2t Preferences

1. **General → Also save… → Export timed transcript as WebVTT**
2. **Tools & advanced → Speakers (pyannote diarize)**
   - **Hugging Face token**
   - **Python path (venv with pyannote)** → `…\Scripts\python.exe`
   - **run_diarize.py path (optional)**: leave empty for automatic lookup of `tools/diarize/run_diarize.py`
   - Enable **Diarize speakers after transcription (pyannote)**
   - **If diarize fails**: **Keep transcript without Person tags (recommended)** (default) or **Fail the job**
3. Click **Save changes**.

ASR (large-v3 + `-l ru`) is unchanged; Person tags are merged after.

## Manual CLI test

```powershell
$env:HF_TOKEN = "hf_..."
.\.venv\Scripts\python.exe .\run_diarize.py --wav sample.wav --out-json out.json
```
