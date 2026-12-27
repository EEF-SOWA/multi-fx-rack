# Pocket23

**한국어** | [English](README.en.md)

EON Audio의 휴대용 콘솔 스타일 23슬롯 스테레오 멀티 이펙트 플러그인입니다. 모든 모듈이 고정된 직렬 체인으로 한 화면에 배치되어 있어, 원하는 모듈만 켜거나 주사위를 굴려 우연한 조합을 만들 수 있습니다. Rust로 [nih-plug](https://github.com/robbert-vdh/nih-plug)와 egui를 사용해 작성되었으며, VST3, CLAP 및 스탠드얼론을 지원합니다.

![Pocket23: 22개의 이펙트 모듈이 그리드로 배치되고 7개가 켜져 있으며 하단에 Output과 Random 카드가 있는 화면](docs/pocket23-ui.png)

*플러그인 자체 UI 코드로 렌더링한 화면이며, 7개 모듈을 기본 설정으로 켠 상태입니다.*

## 다운로드

**[최신 릴리스 다운로드](https://github.com/EEF-SOWA/pocket23/releases/latest)**

| 파일 | 내용물 |
| --- | --- |
| **macOS ZIP** (`Pocket23-macOS.zip`, Apple Silicon) | `VST3` / `CLAP` / `Standalone` + `INSTALL.txt` |
| **Windows x64 ZIP** (`Pocket23-Windows-x64.zip`) | `VST3` / `CLAP` / `Standalone` + `INSTALL.txt` |

DAW를 종료하고 파일을 아래 폴더에 복사한 뒤 플러그인을 다시 스캔하세요.

**macOS**

- VST3: `~/Library/Audio/Plug-Ins/VST3/`
- CLAP: `~/Library/Audio/Plug-Ins/CLAP/`
- Standalone (`.app`): `/Applications/`

모든 사용자용으로 설치하려면 `~/Library` 대신 `/Library`를 사용합니다.

**Windows**

- VST3: `C:\Program Files\Common Files\VST3\`
- CLAP: `C:\Program Files\Common Files\CLAP\`
- Standalone (`.exe`): 원하는 폴더에서 실행

macOS 빌드는 ad-hoc 서명만 되어 있고 공증(notarization)은 받지 않아 처음 실행할 때 차단될 수 있습니다. 해결 방법은 ZIP 안의 `INSTALL.txt`에 있습니다.

## 이펙트

신호는 슬롯 번호 순서대로 통과하며, 순서는 고정되어 있습니다.

| 그룹 | 모듈 (슬롯) |
| --- | --- |
| **Tone** | Amp (01), Filter (08), Widener (21) |
| **Sat** | Tube (02), Dual Triode (03), Drive (04), Tape (06), Clipper (07), Bitcrush (20) |
| **Dyn** | Comp (05), Beat Repeat (10), Gated Verb (15), Tape Stop (22) |
| **Time** | Granulizer (09), Reverser (11), Doubler (12), Slap (13), Delay (14), Shimmer (16), Chorus (17), Flanger (18), Phaser (19) |
| **Out** | Output (23): 레벨, 그룹 믹스 및 셸프 EQ |

[EFFECT_TYPES.md](EFFECT_TYPES.md)에서 각 이펙트 유형을 설명하고 이 랙에 포함된 모듈을 표시합니다.

## 조작법

새 인스턴스를 열면 모든 모듈이 바이패스 상태입니다. 모든 모듈이 꺼져 있고 Output과 셸프 EQ가 0 dB일 때 오디오는 비트 단위로 그대로 통과합니다.

| 동작 | 결과 |
| --- | --- |
| 카드 클릭 | 모듈 켜기/끄기 |
| 하단 레일의 번호 클릭 | 카드로 이동하지 않고 동일하게 켜기/끄기 |
| 레일 위를 드래그 | 처음 누른 번호의 상태를 지나가는 모든 번호에 적용 |
| 노브를 위아래로 드래그 | 값 변경 |
| 노브 더블 클릭 | 기본값으로 초기화 |
| 바이패스된 카드 위에 커서 올리기 | 현재 설정값 표시 |
| RANDOM 카드 또는 **A** 클릭 | 새 설정 무작위 생성 |
| **B** | 마지막 랜덤 적용 되돌리기 (최대 16단계) |

### Output

- **Output**: 최종 출력 레벨, −30 ~ +12 dB.
- **Group mix**: Tone, Sat, Dyn, Time은 각 색상 그룹에서 켜져 있는 모든 모듈의 이펙트 양을 일괄 조절합니다. 100%면 설정 그대로, 0%면 이펙트를 제외합니다. Tape Stop은 이펙트를 섞는 대신 재생을 멈추는 방식이므로 영향을 받지 않습니다.
- **Shelf EQ**: Low / LoHz (40–400 Hz에서 ±12 dB) 및 High / HiHz (2–16 kHz에서 ±12 dB).

### Random

- **Amount**: 각 노브가 무작위 목표값 쪽으로 이동하는 정도.
- **Range**: 노브 중앙을 기준으로 무작위 값이 떨어질 수 있는 범위.
- **Chance**: 실제로 값이 바뀔 노브의 비율.
- **Mods**: 각 모듈의 켜기/끄기 상태가 뒤집힐 확률 (기본값 0%).

랜덤 실행 시 레벨 트림(Output, Amp Level, Comp Makeup, Drive), 그룹 믹스, 셸프 EQ, Tape Stop 스위치는 변경되지 않습니다.

## 빌드 및 테스트

[Rust 툴체인](https://rustup.rs)이 필요합니다.

```sh
cargo xtask bundle multi_fx_rack --release   # target/bundled/
cargo test
cargo clippy --lib --tests
```

Linux에서는 nih-plug 빌드에 X11, XCB, OpenGL, ALSA, JACK 개발 패키지도 필요합니다.

DAW 없이 스탠드얼론으로 실행하려면:

```sh
cargo build --release && ./target/release/multi_fx_rack --backend dummy
```

UI 테스트는 창을 띄우지 않고 실제 에디터 코드를 실행합니다. 텍스트가 잘리거나 겹치거나 다른 요소에 가려지면 테스트가 실패합니다. UI 변경 후 위 스크린샷을 다시 생성하려면:

```sh
UPDATE_SCREENSHOT=1 cargo test --lib ui_snapshot
```

## 검증

| 항목 | 상태 |
| --- | --- |
| `cargo test` | macOS arm64 및 Linux x86_64에서 72 passed |
| `cargo clippy --lib --tests` | 오류 없음; 기존 스타일 경고 유지 |
| Release bundle | macOS arm64에서 빌드 완료 (`VST3`, `CLAP`, standalone) |
| `pluginval --strictness-level 10` (VST3) | macOS arm64에서 Passed |
| `clap-validator` (CLAP) | macOS arm64에서 34 passed, 0 failed, 10 skipped |
| DAW 로딩 및 청취 테스트 | 이 버전에서는 아직 미확인 |

번들 검증 명령:

```sh
clap-validator validate --only-failed "target/bundled/Pocket23.clap"
pluginval --strictness-level 10 --validate "target/bundled/Pocket23.vst3"
```

이 빌드는 nih-plug 포크(`de421011` 리비전에 [nih-plug#286](https://github.com/robbert-vdh/nih-plug/pull/286)의 CLAP 상태 수정 사항을 반영한 버전)를 고정해 사용합니다. 자세한 내용은 `Cargo.toml`을 참고하세요.

## DSP 노트

- Amp부터 Clipper까지는 하나의 블록으로 묶여 4x(88.2/96 kHz에서는 2x, 그 이상에서는 1x) 오버샘플링으로 동작하며 1차 ADAA를 함께 적용합니다. 필터는 minimum-phase polyphase IIR halfband를 사용하므로 호스트에 보고할 레이턴시는 없지만, 해당 모듈 중 하나라도 켜져 있으면 44.1/48 kHz에서 약 4샘플의 그룹 딜레이가 추가됩니다.
- Clipper는 천장(ceiling)보다 3 dB 아래에서 클리핑한 뒤 다운샘플링 이후 천장에서 클램핑합니다. 이 여유가 없으면 밀도 높은 신호에서 다운샘플러가 최대 +3 dB까지 오버슈트하며, 클램프만 쓰면 오버샘플링의 에일리어싱 억제 효과를 잃게 됩니다.
- 모든 모듈 바이패스는 10 ms 동안 크로스페이드한 뒤 내부 상태를 초기화하므로, 다시 켰을 때 이전 오디오가 재생되지 않습니다. Beat Repeat 루프는 4 ms 동안 sin/cos 크로스페이드합니다.
- 호스트 입력 샘플은 진입 시 한 번 검사하여 NaN 또는 Inf가 모든 필터와 딜레이 라인에 고착되지 않고 무음으로 대체되도록 합니다.
- 피치 업 그레인(+5 st 초과)과 Shimmer의 옥타브 업 시프터는 quarter-band 로우패스(오버샘플러의 하프밴드를 풀 레이트에서 실행, 0.273 fs부터 -103 dB)를 거쳐 읽습니다. 그렇지 않으면 2배속으로 읽을 때 샘플레이트의 1/4 이상 대역이 가청 대역으로 폴드백됩니다.
- 파라미터 스무더는 켜져 있거나 페이드아웃 중인 모듈에 대해서만 갱신됩니다. 모든 모듈이 바이패스된 상태에서 전체 스무더를 매 샘플 갱신하면 코어의 약 0.6%를 소모했습니다.
- Shimmer의 피치 시프트 피드백은 `1 - comb feedback`으로 스케일링되어 모든 Decay 값에서 루프 게인이 1 미만으로 유지되고 테일이 항상 감쇠합니다. 스케일링하지 않으면 tanh에 걸릴 때까지 루프가 커져 무한히 울리게 됩니다.
- 컴프레서의 디텍터는 각 피크를 12 ms 동안 유지해 게인이 저음 파형을 타지 않도록 합니다(기본 타임 기준 50 Hz THD가 0.75%에서 측정 불가 수준으로 감소). 또한 순간 레벨이 아닌 피크에 반응하므로, 같은 스레시홀드에서 노이즈가 많은 소스는 이전보다 몇 dB 더 강하게 압축됩니다.
- Chorus와 Granulizer는 equal-power 게인으로 드라이/웨트를 혼합하며, 그레인은 Hann 윈도우에 맞게 정규화됩니다. Amp 출력도 다른 드라이브 스테이지와 마찬가지로 sqrt(gain)으로 나눕니다. 기본 설정에서 이 모듈들을 켜도 -18 dBFS 기준 레벨 변화는 2 dB 미만입니다.
- 딜레이 라인은 4-point Hermite 보간을 사용합니다. 딜레이 타임은 스무딩되어 클릭 없이 테이프 스타일로 글라이드합니다.
- Delay 또는 Shimmer가 켜져 있으면 입력이 멈춰도 테일이 잘리지 않도록 `ProcessStatus::KeepAlive`를 반환합니다.
- Chorus: 12 ms 기본 딜레이, 90° 위상차를 둔 2보이스 LFO.
- Flanger: 0.5–8 ms 스윕 딜레이, -70% ~ +70% 피드백(음수 피드백은 콤 피크를 노치 위치로 이동).
- Phaser: 채널당 4단 올패스 필터, 피드백 최대 70% 제한.
- Reverser: 최근 입력을 Size 길이의 청크로 나누어 역재생하며, 반 청크 간격으로 배치된 두 리더의 sin² 윈도우 합이 1이 되도록 하여 청크 경계에서 클릭이 발생하지 않습니다.
- Tape Stop: 켜면 Stop ms에 걸쳐 재생 속도를 0까지 줄이며(볼륨도 속도를 따름), 바이패스하면 실시간 신호에서 Start ms에 걸쳐 다시 가속하며 크로스페이드합니다. 입력은 항상 녹음되므로 언제든 즉시 정지를 시작할 수 있습니다.
- Bitcrusher: 2–16 bit, 1–32x sample-hold, 의도적인 에일리어싱.
- Widener: 미드/사이드 폭 0–200%.

## 라이선스

이 저장소의 코드는 ISC 라이선스를 따릅니다([LICENSE](LICENSE) 참고, `Cargo.toml`에도 명시).

- **VST3 빌드**: nih-plug의 VST3 바인딩은 GPLv3이므로, VST3 빌드를 배포할 경우 GPLv3 조건을 준수해야 합니다.
- **Silkscreen** (`assets/Silkscreen-Regular.ttf`): SIL Open Font License 1.1 ([`assets/Silkscreen-OFL.txt`](assets/Silkscreen-OFL.txt) 참고). 출처: [google/fonts](https://github.com/google/fonts/tree/main/ofl/silkscreen).
- **노브 라벨 및 툴팁**은 egui에 번들된 폰트(Hack, Ubuntu Light 및 이모지 폰트 2종)를 사용하며, [`epaint_default_fonts`](https://crates.io/crates/epaint_default_fonts)에 포함된 라이선스를 따릅니다.
- `.claude/skills/plugindev`는 [Hornfisk/plugindev-plugin](https://github.com/Hornfisk/plugindev-plugin)에서 가져온 MIT 라이선스입니다.

VST는 Steinberg Media Technologies GmbH의 등록 상표입니다.
