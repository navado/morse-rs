import os
from array import array
from typing import Any, Iterable, List, Literal, Optional, TypedDict, Union

import numpy as np
import numpy.typing as npt

__version__: str

Samples = Union[npt.NDArray[np.floating[Any]], npt.NDArray[np.integer[Any]], array, bytes, Iterable[float]]
Status = Literal["ok", "no_signal", "low_confidence"]

class DecodeResult(TypedDict):
    text: str
    raw: List[str]
    carrier_hz: Optional[float]
    wpm: Optional[float]
    snr_db: Optional[float]
    timing_misfit: Optional[float]
    status: Status

class PartialEvent(TypedDict):
    kind: Literal["partial"]
    seg: int
    text: str
    raw: str
    start_s: float
    end_s: float

class ReviseEvent(TypedDict):
    kind: Literal["revise"]
    seg: int
    text: str
    raw: str

class FinalEvent(TypedDict):
    kind: Literal["final"]
    seg: int
    text: str
    raw: str

class MetaEvent(TypedDict):
    kind: Literal["meta"]
    status: Status
    carrier_hz: Optional[float]
    wpm: Optional[float]
    snr_db: Optional[float]

StreamEvent = Union[PartialEvent, ReviseEvent, FinalEvent, MetaEvent]

def default_config() -> dict[str, Any]: ...
def decode_pcm(samples: Samples, sr: int, **config: Any) -> DecodeResult: ...
def decode_file(path: Union[str, os.PathLike[str]], **config: Any) -> DecodeResult: ...

class StreamDecoder:
    sr: int
    def __init__(self, sr: int, **config: Any) -> None: ...
    def push(self, samples: Samples) -> List[StreamEvent]: ...
    def flush(self) -> List[StreamEvent]: ...
    @property
    def text(self) -> str: ...
