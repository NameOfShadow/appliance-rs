"""Optional FastAPI service using the prepared ASGI dependencies."""

import os

from fastapi import FastAPI
from uvicorn import run

app = FastAPI()


@app.get("/health")
async def health() -> dict[str, str | int]:
    return {"status": "ok", "uid": os.getuid()}


if __name__ == "__main__":
    run(app, host="0.0.0.0", port=8080, loop="asyncio", http="h11")
