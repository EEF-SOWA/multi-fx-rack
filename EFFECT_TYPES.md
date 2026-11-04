# 오디오 이펙트 종류 총정리

✅ = Multi FX Rack에 들어있음

## 1. 다이내믹스 (음량 제어)
| 이펙트 | 하는 일 | 핵심 파라미터 |
|---|---|---|
| ✅ Compressor | 큰 소리를 눌러 다이내믹 레인지 축소 | Threshold, Ratio, Attack, Release, Knee, Makeup |
| Limiter | 천장(ceiling) 위로 절대 안 넘게 (무한대 비율 컴프) | Ceiling, Release, Lookahead |
| ✅ Clipper | 천장 위 파형을 잘라냄. 리미터보다 빠르고 공격적 | Ceiling, Hard/Soft |
| Expander / Gate | 작은 소리를 더 줄이거나 끊음 (노이즈 제거) | Threshold, Range, Hold |
| Transient Shaper | 어택/서스테인만 따로 키우거나 줄임 | Attack, Sustain |
| Multiband Comp | 주파수 대역별로 따로 컴프 | Crossover, 대역별 컴프 |
| Sidechain / Ducking | 다른 신호(킥 등)에 맞춰 음량을 눌러줌 | Sidechain 입력, Depth |
| De-esser | 치찰음(ㅅ, ㅊ) 대역만 압축 | Frequency, Threshold |

## 2. 새츄레이션 / 디스토션 (배음 추가)
| 이펙트 | 하는 일 |
|---|---|
| ✅ Drive / Overdrive | 부드러운 tanh 계열 클리핑, 따뜻한 배음 |
| Distortion / Fuzz | 강한 클리핑, 거친 배음 |
| ✅ Tape / Tube Saturation | 테이프·진공관 특성 모델링 (짝수 배음, 컴프감) |
| Bitcrusher | 비트 깊이 감소, 디지털 노이즈 |
| Sample-rate Reducer (Decimator) | 샘플레이트 감소, 에일리어싱 |
| Waveshaper | 임의 전달 곡선으로 파형 변형 |
| ✅ Amp Sim | 프리앰프 클리핑 + 3밴드 톤스택 + 캐비닛 대역 제한 |
| ✅ Dual Triode | 진공관 2단(12AX7 두 반쪽) 캐스케이드 |
| Exciter | 고역 배음만 살짝 추가해서 선명하게 |

## 3. 필터 / EQ (주파수 제어)
| 이펙트 | 하는 일 |
|---|---|
| ✅ Lowpass Filter | 고역 차단 (공진 Resonance 포함) |
| Highpass / Bandpass / Notch | 저역 차단 / 특정 대역만 / 특정 대역 제거 |
| Parametric EQ | 원하는 주파수를 정밀하게 부스트·컷 |
| Shelf EQ | 저역 또는 고역 전체를 올리고 내림 |
| Graphic EQ | 고정 대역 슬라이더 |
| Dynamic EQ | 레벨에 반응해서 움직이는 EQ |
| Formant Filter | 모음(아·이·우) 느낌 필터 |
| Comb Filter | 짧은 딜레이로 빗살 모양 주파수 응답 |

## 4. 모듈레이션 (시간에 따라 흔들기)
| 이펙트 | 하는 일 |
|---|---|
| Chorus | 살짝 피치가 흔들리는 사본을 섞어서 두껍게 |
| ✅ Doubler | 짧게 지연되고 살짝 흔들리는 사본 2개를 좌우로 (더블 트래킹 흉내) |
| Flanger | 아주 짧은 딜레이를 흔들어서 제트기 소리 |
| Phaser | 올패스 필터 위상 이동, 쉭쉭 소리 |
| Tremolo | 음량을 LFO로 흔들기 |
| Vibrato | 피치를 LFO로 흔들기 |
| Auto-pan | 좌우 위치를 LFO로 흔들기 |
| Ring Mod | 신호에 사인파를 곱해서 금속성 소리 |
| Auto-wah / Envelope Filter | 입력 크기에 따라 필터가 움직임 |
| Rotary (Leslie) | 회전 스피커 시뮬레이션 |

## 5. 시간 기반 (공간감)
| 이펙트 | 하는 일 |
|---|---|
| ✅ Delay / Echo | 반복 메아리 (Feedback, Mix) |
| Ping-pong Delay | 좌우로 번갈아 튀는 딜레이 |
| Tape Delay | 피치 흔들림과 고역 감쇠가 있는 빈티지 딜레이 |
| Reverb (Hall, Room, Plate, Spring) |
| ✅ Gated Reverb | 게이트로 잔향을 뚝 끊는 80년대 드럼 사운드 |
| ✅ Slap Delay | 40~200ms 짧은 한 번 메아리 (로커빌리 보컬) | 공간 잔향 |
| Convolution Reverb | 실제 공간 임펄스 응답으로 잔향 |
| ✅ Shimmer | 리버브 피드백에 옥타브 업 피치시프트, 천상의 패드 |
| Reverse Reverb | 잔향이 거꾸로 차오름 |

## 6. 피치 / 타임
| 이펙트 | 하는 일 |
|---|---|
| Pitch Shifter | 템포 유지하고 음정만 변경 |
| Harmonizer | 원음 + 화음 음정 추가 |
| Auto-tune / Pitch Correction | 가장 가까운 음계로 보정 |
| Time Stretch | 음정 유지하고 길이만 변경 |
| Octaver | 한 옥타브 위·아래 추가 |
| Formant Shift | 음색(목소리 크기감)만 이동 |

## 7. 그래뉼러 / 글리치 / 리듬
| 이펙트 | 하는 일 |
|---|---|
| ✅ Granulizer | 소리를 작은 알갱이(grain)로 쪼개서 재배열 |
| ✅ Beat Repeat / Stutter | 박자 단위 조각을 반복 |
| Tape Stop | 테이프 멈추듯 피치가 떨어짐 |
| Reverser | 조각을 거꾸로 재생 |
| Gater / Trance Gate | 리듬 패턴으로 소리를 끊음 |
| Buffer Shuffler | 박자 조각 순서를 섞음 |
| Freeze | 현재 소리를 무한히 지속 |

## 8. 스테레오 / 공간 이미징
| 이펙트 | 하는 일 |
|---|---|
| Stereo Widener | 좌우 폭 확대 |
| Mid/Side 처리 | 가운데와 사이드를 따로 처리 |
| Haas Effect | 한쪽에 수 ms 딜레이를 줘서 넓게 |
| Panner | 좌우 위치 |
| Binaural / 3D | 헤드폰용 입체 음향 |

## 9. 유틸리티 / 분석
Gain, Phase invert, Mono maker, DC offset 제거, Dither, Metering (LUFS, Peak, Spectrum).

---

### 다음 추가 후보 (이 랙 구조에 붙이기 쉬운 것)
1. **Compressor**: 랙에 다이내믹스 처리가 없어서 제일 실용적
2. **Chorus / Flanger**: 딜레이 버퍼를 그대로 재사용 가능
3. **Bitcrusher**: 코드 몇 줄
4. **Tape Stop / Reverser**: Beat Repeat의 히스토리 버퍼 재사용
5. **Stereo Widener (M/S)**: 프레임 단위 구조라 간단
