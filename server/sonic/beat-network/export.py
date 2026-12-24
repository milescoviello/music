import hashlib
import sys
import urllib.request

import torch
from beat_this.inference import load_model

CHECKPOINT = "https://cloud.cp.jku.at/public.php/dav/files/7ik4RrBKTS273gp/small0.ckpt"
SHA256 = "6074be2c4d490c5f6101fcc374a1ec72ae93456e23bb6019783b849f5dc7d47b"
FRAMES, BANDS = 1500, 128


class Logits(torch.nn.Module):
    def __init__(self, network):
        super().__init__()
        self.network = network

    def forward(self, spectrogram):
        found = self.network(spectrogram)
        return found["beat"], found["downbeat"]


def main(target: str) -> None:
    checkpoint, _ = urllib.request.urlretrieve(CHECKPOINT)
    with open(checkpoint, "rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    if digest != SHA256:
        sys.exit(f"the checkpoint is not the one expected: sha256 {digest}")
    # The older exporter: tract runs what it writes, to 1.4e-5 of PyTorch's own answer.
    torch.onnx.export(Logits(load_model(checkpoint)).eval(), (torch.zeros(1, FRAMES, BANDS),), target,
                      input_names=["spectrogram"], output_names=["beat", "downbeat"], opset_version=17, dynamo=False)


if __name__ == "__main__":
    main(sys.argv[1])
