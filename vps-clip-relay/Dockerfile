FROM python:3.12-slim

WORKDIR /app

COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt

COPY server.py .

ENV CLIP_DATA_DIR=/data
ENV PUBLIC_HOST=0.0.0.0
ENV PUBLIC_PORT=8765
ENV SYNC_HOST=0.0.0.0
ENV SYNC_PORT=8766

VOLUME ["/data"]
EXPOSE 8765 8766

CMD ["python", "server.py"]
