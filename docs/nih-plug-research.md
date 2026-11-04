# nih-plug 지원 자료 조사 (2026-11-04)

## Answer
- **적용함**: Hornfisk/plugindev-plugin 스킬(프로젝트 `.claude/skills/plugindev`), clap-validator 검증, 스킬 기반 수정(더블클릭 직접 감지, persist 키 버전업, release LTO/strip).
- **upstream nih-plug는 maintenance mode**. 커뮤니티 후속은 nice-plug(Codeberg, v0.4.x, "experimental"). [web, community, GitHub 3레인 일치 → confirmed]
- **VST3 빌드는 GPLv3 적용**(vst3-sys 바인딩). 배포 시 주의. [web, 이전 조사 → confirmed]
- 대안 프레임워크 truce가 2026-06 1.0 출시(VST/AU/CLAP/AAX). [community 단독]

## Details

### 에이전트 스킬 / 지시 파일
- Hornfisk/plugindev-plugin: nih-plug+egui 전용 SKILL.md, MIT, 5★, 2026-05 — https://github.com/Hornfisk/plugindev-plugin [web, GitHub]
- contrapunk-audio/contrapunk `.claude/skills/contrapunk-nih-plug-skeleton/SKILL.md`, MIT, 83★ — https://github.com/contrapunk-audio/contrapunk [GitHub 단독, 내용 미검토]
- CLAUDE.md/AGENTS.md에 nih_plug 언급: grainiac, bus_channel_strip, nxe-plugins 등 [GitHub 단독]

### 검증 도구
- clap-validator (free-audio, MIT): `clap-validator validate X.clap --only-failed` [web, GitHub, community]
- VST3: SDK `validator -e X.vst3`; AU(clap-wrapper 경유): `auval -strict -v aufx ...` — clap-wrapper CI 참고 [web 단독]
- pluginval: CLAP 미지원(2차 출처) [community 단독]

### 참고할 오픈소스 플러그인
- 스터터: nih-plug `plugins/buffr_glitch` (buffer.rs 크로스페이드) → Beat Repeat에 적용
- 그래뉼러: christian-grothe/grainiac (MIT), ardura/Actuate (GPL-3.0)
- 리버브/컴프: Actuate `src/fx/`, magnetophon/lamb-rs (AGPL, 룩어헤드 리미터)
- macOS 서명+노타라이즈 CI: nikhilunni/demucs-rs release.yml (유료 Apple 계정 필요)

### 크레이트 (crates.io 2026-11)
fundsp 0.23 (MIT/Apache), realfft 3.5 (MIT), egui_knob 0.6 (MIT), synfx-dsp(GPL, 비활성), dasp(2020, 정체)

### 주의점
- `assert_process_allocs`: 패닉 메시지 포맷도 할당 → 패닉 디버깅 시 일시 해제
- baseview는 `double_clicked()` 미발생 → 클릭 간격 직접 측정 [스킬]
- 노브 표시는 `unmodulated_*` 값 사용 (모듈레이션 지터 방지) [스킬]
- VST3 노타라이즈: zip/pkg로 제출, 내부 moduleinfo.json 서명 필요 [community 단독]

## For this codebase
| 필요 | 상태 | 위치 |
|---|---|---|
| 꼬리 유지 | 적용 | lib.rs `process` 끝 `KeepAlive` |
| 바이패스 클릭 제거 | 적용 | fx.rs `Ramp`, lib.rs `Ramps` |
| 디스토션 에일리어싱 | 적용 (ADAA) | fx.rs `Adaa` |
| Beat Repeat 크로스페이드 | 적용 | fx.rs `Repeater::process` |
| 딜레이 Time 스무딩 | 적용 | lib.rs delay `time` 파라미터 |
| CLAP 메타데이터 | 적용 | lib.rs `ClapPlugin` |
| clap-validator | 적용 (30/34 실패 4는 upstream) | README |
| 오버샘플링 | 미적용 | ADAA로 대체, 필요 시 2x 추가 |
| CI / 서명 | 미적용 | 유료 Apple 계정 없음 → ad-hoc만 가능 |
| AU 포맷 | 미적용 | clap-wrapper-rs 필요 |

## Lane status
| Lane | Status | Notes |
|---|---|---|
| web | partial | 서브에이전트 없이 직접 검색 |
| GitHub | partial | gh 검색 API rate limit |
| community | partial | X/YouTube/Discord 미설정 |
| codebase | ok | |
| search (Bright Data) | skipped | API 키 없음 |
| academic | skipped | 무관 |

## Not covered
contrapunk 스킬 본문, nice-plug 변경 이력, notarytool 실제 절차(유료 계정 필요).
