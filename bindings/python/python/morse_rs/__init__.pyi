import os
from array import array
from typing import Any, Iterable, List, Literal, Optional, Protocol, TypedDict, Union

# numpy is optional: arrays are typed structurally, so this stub needs no numpy.
class _Array(Protocol):
    @property
    def ndim(self) -> int: ...
    @property
    def dtype(self) -> Any: ...
    def tobytes(self) -> bytes: ...

__version__: str

class MorseError(ValueError): ...

Samples = Union[_Array, array, bytes, bytearray, memoryview, Iterable[float]]
DType = Literal["f32", "i16"]
Status = Literal["ok", "no_signal", "low_confidence"]

class Segment(TypedDict):
    alphabet: str
    table: str
    text: str
    start_s: float
    end_s: float

class _TokenInfoBase(TypedDict):
    text: str
    start_s: float
    end_s: float
    pack: str
    kind: str
    meaning: str

class TokenInfo(_TokenInfoBase, total=False):
    value: str

class _DecodeResultBase(TypedDict):
    text: str
    raw: List[str]
    carrier_hz: Optional[float]
    wpm: Optional[float]
    snr_db: Optional[float]
    timing_misfit: Optional[float]
    status: Status

class DecodeResult(_DecodeResultBase, total=False):
    segments: List[Segment]
    tokens: List[TokenInfo]
    warnings: List[str]

class ChannelDecode(TypedDict):
    id: int
    freq_hz: float
    snr_db: float
    freq_range_hz: List[float]
    result: DecodeResult

class PackInfo(TypedDict):
    id: str
    name: str
    lang: str
    table: str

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

class CodeEvent(TypedDict):
    kind: Literal["code"]
    token: TokenInfo

StreamEvent = Union[PartialEvent, ReviseEvent, FinalEvent, MetaEvent, CodeEvent]

def default_config() -> dict[str, Any]: ...
class Priors(dict[str, Any]):
    def __init__(
        self,
        *,
        wpm: Optional[float] = None,
        carrier_hz: Optional[float] = None,
        alphabet: Optional[str] = None,
        packs: Optional[List[str]] = None,
        codes: Optional[List[str]] = None,
        polarity: Optional[Literal["bright", "dark"]] = None,
        front_end: Optional[Literal["tone", "taps", "video"]] = None,
        weight: Optional[float] = None,
    ) -> None: ...

Snapshot = Union[str, bytes, dict[str, Any]]

def decode_pcm(samples: Samples, sr: int, priors: Optional[dict[str, Any]] = None, *, dtype: Optional[DType] = None, **config: Any) -> DecodeResult: ...
def load_pack(pack: Union[bytes, bytearray, memoryview, str, os.PathLike[str]]) -> PackInfo: ...
def loaded_packs() -> List[PackInfo]: ...
def priors_from_snapshot(snapshot: Snapshot, elapsed_s: Optional[float] = None, half_life_s: Optional[float] = None) -> dict[str, Any]: ...
def decode_file(path: Union[str, os.PathLike[str]], **config: Any) -> DecodeResult: ...
def decode_channels(samples: Samples, sr: int, *, dtype: Optional[DType] = None, **config: Any) -> List[ChannelDecode]: ...

class StreamDecoder:
    sr: int
    def __init__(self, sr: int, priors: Optional[dict[str, Any]] = None, **config: Any) -> None: ...
    @classmethod
    def resume(cls, sr: int, snapshot: Snapshot, half_life_s: Optional[float] = None, **config: Any) -> "StreamDecoder": ...
    def snapshot(self, text_context: bool = True) -> dict[str, Any]: ...
    def push(self, samples: Samples, *, dtype: Optional[DType] = None) -> List[StreamEvent]: ...
    def flush(self) -> List[StreamEvent]: ...
    @property
    def text(self) -> str: ...
