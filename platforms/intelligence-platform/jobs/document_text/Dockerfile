# The document text job: pdfplumber for the PDF text layer, ocrmypdf with
# Tesseract (kor) for the pages that are scans, drawn first at a fixed resolution by Ghostscript, LibreOffice with the H2Orestart filter to print
# HWP 5 / HWPX to PDF. The tools run as child processes of `python -m document_text.run`.
# Build from platforms/: docker build -f intelligence-platform/jobs/document_text/Dockerfile .
# Dockerfile.dockerignore beside this file lets in only what the COPY lines below take.

# The second reader's model (document_text/second_look.py): korean-pii-e5-base (MIT) as published at one commit, each file
# checked by hash, written down for ONNX Runtime here so that PyTorch stays out of the image.
FROM python:3.14.11-slim-trixie@sha256:6d1ef73b35eb9aa9e2e268517bc82e2e8ec7a74dbac397b46c70b020331084d0 AS second-look
ENV PIP_DISABLE_PIP_VERSION_CHECK=1 HF_HUB_OFFLINE=1
ARG PUBLISHED=https://huggingface.co/FrameByFrame/korean-pii-e5-base/resolve/a308c54b4407819624a5661e31e162a269f39818
COPY intelligence-platform/jobs/document_text/requirements-model.txt /tmp/requirements.txt
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /tmp/requirements.txt
ADD --checksum=sha256:06b000685c6d52f89bbc1e7328564f088045a96bba1f51f3bd27bb12f5950d9b $PUBLISHED/config.json /published/
ADD --checksum=sha256:4bb37c06ecb0da28b1d4f76e9c587bacea0b0cd9991e8771846d13bfde35f221 $PUBLISHED/LICENSE /published/
ADD --checksum=sha256:d0091a328b3441d754e481db5a390d7f3b8dabc6016869fd13ba350d23ddc4cd $PUBLISHED/tokenizer.json /published/
ADD --checksum=sha256:923ff800e1743c25abbbe9eda86a66ec23b5983754c1af66c09dbe3633e4d56b $PUBLISHED/model.safetensors /published/
COPY intelligence-platform/jobs/document_text/export_model.py /tmp/export_model.py
RUN mkdir /model && cp /published/config.json /published/tokenizer.json /published/LICENSE /model/ \
 && python /tmp/export_model.py /published /model && chmod -R a+rX /model

FROM python:3.14.11-slim-trixie@sha256:6d1ef73b35eb9aa9e2e268517bc82e2e8ec7a74dbac397b46c70b020331084d0

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    PIP_DISABLE_PIP_VERSION_CHECK=1

# H2Orestart v0.8.0 (2026-10-18), the HWP/HWPX import filter LibreOffice loads; checked by hash.
ARG H2ORESTART_URL=https://github.com/ebandal/H2Orestart/releases/download/v0.8.0/H2Orestart.oxt
ARG H2ORESTART_SHA256=f36c19fa6b7dff1cf34114d926bdc088e6bcfa7fdc93d67eaafd3f572be1d62c

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl \
      libreoffice-writer-nogui libreoffice-java-common default-jre-headless \
      ocrmypdf ghostscript tesseract-ocr tesseract-ocr-kor tesseract-ocr-eng \
      fonts-nanum fonts-noto-cjk \
 && curl -fsSL -o /tmp/H2Orestart.oxt "$H2ORESTART_URL" \
 && echo "$H2ORESTART_SHA256  /tmp/H2Orestart.oxt" | sha256sum -c - \
 && unopkg add --shared --suppress-license /tmp/H2Orestart.oxt \
 && rm /tmp/H2Orestart.oxt \
 && apt-get purge -y curl && apt-get autoremove -y \
 && rm -rf /var/lib/apt/lists/*

# Wheels only, every one checked against the lock's hashes.
COPY intelligence-platform/jobs/document_text/requirements.txt /tmp/requirements.txt
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /tmp/requirements.txt \
 && rm /tmp/requirements.txt \
 && useradd --uid 10001 --create-home --shell /usr/sbin/nologin intelligence

COPY --from=second-look /model /opt/intelligence/models/korean-pii-e5
COPY intelligence-platform/config/document-extraction.contract.json /opt/intelligence/config/document-extraction.contract.json
COPY intelligence-platform/config/ksic-divisions.json /opt/intelligence/config/ksic-divisions.json
COPY intelligence-platform/jobs/document_text/document_text /opt/intelligence/jobs/document_text/document_text
# The 지목 table the fact rules read (SSOT 14), at the path it has beside this platform in the repo.
COPY foundation-platform/config/land-categories.contract.json /opt/foundation-platform/config/land-categories.contract.json
# How a person's number is told, which the auction documents and a member's papers are held to too.
COPY foundation-platform/config/personal-data.contract.json /opt/foundation-platform/config/personal-data.contract.json

USER intelligence
WORKDIR /opt/intelligence/jobs/document_text
ENTRYPOINT ["python", "-m", "document_text.run"]
