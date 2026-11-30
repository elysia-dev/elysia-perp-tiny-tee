# tiny-tee

[English](README.md) · 한국어

**tiny-tee 는 [Elysia Perps](#실제-시스템-giwa-sepolia-91342-의-tee-testnet) 에서 돌아가는 TEE enclave 의 tiny 버전이다.**
Elysia Perps 는 모든 블록을 AWS Nitro Enclave 안에서 다시 실행하고, L1 컨트랙트는 그 enclave 가
서명한 블록만 받는다. tiny-tee 는 이 로직을 읽고 돌려 볼 수 있을 만큼 작게 줄인 버전이다.

- **enclave**: 키는 들지만 상태는 들지 않는다
- **host**: 상태를 들지만 신뢰받지 않는다
- **verifier**: L1 컨트랙트 역할. enclave 와 host 둘 다 믿지 않는다

프로토콜 구조, witness 검사, 재실행, 서명은 Elysia Perps 를 따른다. 상태 트리와 거래 규칙은 데모에 필요한 만큼만 남겼고, enclave 는 Nitro 안이 아니라 일반 프로세스로 돈다.

```text
examples/*.json ──▶ host ──── 프레임 (witness + tx + claimed root) ───▶ enclave
 (sequencer 역할)    │  ◀──── 자기가 계산한 root 의 journal 에 대한 서명 ──┘
                     ▼
                  verifier   공개된 값으로 journal 을 다시 만들고 ecrecover 로 서명자를 복원,
                             블록이 마지막으로 받아들인 root 에 이어지는지 확인
```

## 시각 자료

**[README.ko.html](README.ko.html)** 은 `examples/happy_path.json` 을 블록 하나씩 따라간다.

- TEE 설계를 왜 믿을 수 있는가
- 커밋하는 상태 트리의 구조
- tx 마다 트리가 어떻게 바뀌는가
- enclave 가 무엇을 보고 무엇에 서명하는가
- L1 이 무엇을 확인하는가
- 각 `evil_try_*` 가 어디서 막히는가

페이지의 값은 모두 이 코드를 실행해 얻었다. 영문판은 [README.html](README.html) 이다.

```bash
open README.ko.html
```

## 실행

```bash
# 터미널 1
cargo run -p enclave -- --tcp 127.0.0.1:5005

# 터미널 2
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/happy_path.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_1.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_2.json
cargo run -p host -- --tcp 127.0.0.1:5005 run examples/evil_try_3.json
```

## 확인할 수 있는 것

### 1. 입금과 주문이 처리된다

`happy_path.json` 은 다음 순서로 진행된다.

1. 마켓을 연다.
2. 입금 세 건을 반영한다.
3. 주문 하나를 체결한다.
4. 잔고가 모자란 계정의 주문을 거부한다.
5. 걸려 있던 주문을 취소한다.
6. 새 가격에서 두 포지션을 정리한다. user 2 가 얻은 만큼 정확히 user 1 이 잃는다.

블록마다 그 블록이 바꾼 계정과 오더북이 출력된다.

### 2. 악의적인 host 는 틀린 상태를 서명받거나 반영시킬 수 없다

| 파일 | host 가 하는 일 | 막는 쪽 | 이유 |
|---|---|---|---|
| `evil_try_1.json` | witness 안의 계정 리프를 바꾼다 (1,000 → 1,000,000) | enclave | 바뀐 리프는 이전 root 로 접히지 않는다 |
| `evil_try_2.json` | 거부된 주문을 "체결됨" 으로 뒤집는다 | enclave | 주문을 다시 실행하면 다른 판정이 나온다 |
| `evil_try_3.json` | 블록이 서명된 뒤 state root 를 바꾼다 | verifier | 서명에서 다른 키가 복원된다 |

## 실제 시스템: GIWA Sepolia (91342) 의 tee-testnet

tiny-tee 가 본뜬 시스템은 **tee-testnet** 으로 돌고 있다. enclave 가 서명한 블록만 받는
`ElysiaPerpV2` 가 GIWA Sepolia 에 배포돼 있다.

- 체인: chain id 91342, OP-Stack 테스트넷, 블록 약 1초, 기본 통화 ETH
- 익스플로러: https://sepolia-explorer.giwa.io

블록 42,172,959 (2026-11-24) 에 배포했고, 2026-11-27 에 같은 주소에서 업그레이드했다. 업그레이드
내용은 키 일정, 확장 컨트랙트, 비상 지급 분리, 1회용 state root 마이그레이션이다.

| 컨트랙트 | 주소 |
|---|---|
| ElysiaPerpV2 (proxy) | [0xb796D4CAaEb6cbfCFa3470EE201079e846c2F652](https://sepolia-explorer.giwa.io/address/0xb796D4CAaEb6cbfCFa3470EE201079e846c2F652) |
| ElysiaPerpV2_Impl | [0x7e7a37495Cac9498893409dA15d469b651E9174b](https://sepolia-explorer.giwa.io/address/0x7e7a37495Cac9498893409dA15d469b651E9174b) |
| ElysiaPerpV2_Extension | [0x6943D0591F6Baf4b27D21ea08413610Ffed715a8](https://sepolia-explorer.giwa.io/address/0x6943D0591F6Baf4b27D21ea08413610Ffed715a8) |
| MockUSDC (asset 3408) | [0xB2bACB93a5046Fa2A9b5709CB06d41dAb0De6D37](https://sepolia-explorer.giwa.io/address/0xB2bACB93a5046Fa2A9b5709CB06d41dAb0De6D37) |
| MockEL (asset 5382) | [0x15E07efF4Aae45cd7c5BdF093670102243A25661](https://sepolia-explorer.giwa.io/address/0x15E07efF4Aae45cd7c5BdF093670102243A25661) |

| 역할 | 주소 |
|---|---|
| owner | 0x2042c7E7A36CAB186189946ad751EAAe6769E661 |
| enclave (블록 1,342,808 부터 서명) | 0x98bD73eB31553388a4CE01259a63c98D4DAcb30e |
| payer (`executeWithdrawals` 전송) | 0x39bd2e77CD7fE5197aD649a0BC9c79771Ee9eC01 |
| withdrawer (`payStuckWithdrawal`, `refundDeposit`) | 0xD0499A18980f1f650D1d5DdB03cCA9e3363f53cB |
| committer (`commitBlocks` 전송) | 0x9F39d92D6ee5Bf839982C0Fdb0A762Bac5055820 |

tiny-tee 의 verifier 가 "등록된 enclave 키" 라고 부르는 것이 이 `enclave` 주소다. 커밋되는 모든 블록의
journal 은 `ecrecover` 했을 때 이 주소가 나와야 한다. 위 값은 2026-11-30 기준이고, enclave 키는 enclave 가
재시작할 때마다 바뀐다.

## 라이선스

MIT
