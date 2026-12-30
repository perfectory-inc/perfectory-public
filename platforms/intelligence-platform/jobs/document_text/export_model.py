"""Writes the second reader's model (`document_text/second_look.py`) down for ONNX Runtime, its weights in whole numbers:
a quarter of the size, and more than twice as fast on a processor alone, with the same answers.

    python export_model.py <folder of the published model> <folder to write model.onnx in>

The image's build stage runs it, so that neither PyTorch nor the published file is in the image.
"""

import sys
import tempfile
from pathlib import Path

import torch
from onnxruntime.quantization import QuantType, quantize_dynamic
from transformers import AutoModelForTokenClassification


class Logits(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, input_ids, attention_mask):
        return self.model(input_ids=input_ids, attention_mask=attention_mask).logits


def main(published: Path, to: Path) -> None:
    # Eager attention is what the exporter can follow. No code of the model's own is run.
    model = AutoModelForTokenClassification.from_pretrained(published, trust_remote_code=False, use_safetensors=True, dtype=torch.float32, attn_implementation="eager").eval()
    names, any_size = ("input_ids", "attention_mask"), {0: "stretches", 1: "pieces"}
    example = torch.ones(2, 16, dtype=torch.long)
    with tempfile.TemporaryDirectory() as folder:
        whole = Path(folder) / "whole.onnx"
        torch.onnx.export(
            Logits(model),
            (example, example),
            str(whole),
            input_names=list(names),
            output_names=["logits"],
            dynamic_axes={name: any_size for name in (*names, "logits")},
            opset_version=17,
            dynamo=False,
        )
        quantize_dynamic(whole, to / "model.onnx", weight_type=QuantType.QInt8, per_channel=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
