# AI Total Commander 프로젝트 기획서

- 작성일: 2026-12-28
- 상태: 초안 1판
- 방향: Total Commander용 플러그인이 아니라, AI 환경에 맞춘 크로스 플랫폼 파일 관리 프로그램을 새로 개발한다.
- 표기 방법: 링크가 붙은 내용은 출처에서 확인한 사실이다. 확인하지 못한 판단은 **(추정)**, 우리가 정한 수치는 **(목표)**, 전제로 둔 조건은 **(가정)** 으로 표시했다. 가격과 버전은 2026년 12월 28일에 조회한 내용이며, 일부는 그보다 앞서 저장된 페이지 사본이다.
- "AI Total Commander"는 프로젝트를 부르는 임시 이름이다. 출시 이름은 별도로 정해야 한다(11장).

## 1. 요약

**무엇을 만드는가.** Windows, macOS, Linux에서 같은 조작법으로 쓰는 2패널 파일 관리자를 만든다. 사용자는 단축키로 직접 작업할 수도 있고, "작년 계약서만 골라 거래처별로 정리해 줘"처럼 말로 요청할 수도 있다. AI는 파일을 직접 바꾸지 않고 작업 계획만 만든다. 사용자가 계획을 확인하고 승인하면 프로그램이 실행하고 기록을 남긴다.

**조사에서 나온 결론은 네 가지다.**

1. Total Commander의 강점은 두 패널, 키보드 조작, 오래 바뀌지 않는 화면, 플러그인이다. 새 제품도 이 부분이 기존 제품만큼 좋아야 한다. AI 기능만으로 기존 사용자를 옮겨 오기는 어렵다(추정).
2. "AI가 계획하고 사용자가 승인하며 되돌릴 수 있는 2패널 관리자"는 이미 있다. [Final Commander](https://tmnb.nl/finalcommander/)가 Windows와 macOS에서 이 방식을 제공하고 개인에게는 무료다. 따라서 이 방식은 기본 요건으로 보고, 차별점은 다른 곳에서 찾아야 한다.
3. 운영체제도 같은 방향으로 가고 있다. macOS 27의 Siri AI는 [Finder 폴더 정리](https://pirkkaraisanen.com/blog/what-siri-ai-can-do-finder-apple-photos-macos-27-3/)를 하고, Windows는 [파일 탐색기 MCP 커넥터](https://learn.microsoft.com/en-us/windows/ai/mcp/overview)를 시험판으로 제공한다.
4. AI 에이전트가 파일을 대량으로 지웠다는 보고가 여러 건 있다. 삭제 범위 제한과 복구 기능은 첫 버전부터 있어야 한다.

**권장안**

| 항목 | 권장 |
|---|---|
| 차별점 | 세 운영체제 지원, 로컬 AI 기본 제공, 한국어 내용 검색, 외부 AI 에이전트가 쓸 수 있는 안전한 파일 작업 창구(MCP 서버) |
| 기술 | Rust 코어 + Tauri 2 화면. 6주 시제품에서 성능 기준을 못 맞추면 GPUI로 바꾼다 |
| 첫 공개 범위 | Windows와 macOS 먼저, Linux는 1.0에서 정식 지원 |
| 기간 | 개발자 2명과 디자이너 0.5명 기준 약 44주(추정) |
| 수익 | 기본 기능 무료, Pro는 1회 구매. 클라우드 AI는 사용자 본인의 API 키로 연결 |

## 2. Total Commander가 인기 있었던 이유

### 2.1 제품 개요

- 1993년 9월 25일 Windows Commander라는 이름으로 처음 나왔고, Microsoft의 상표 문제 제기로 2002년에 이름을 바꿨다. 32비트판은 Delphi, 64비트판은 Lazarus로 만든다. ([Wikipedia](https://en.wikipedia.org/wiki/Total_Commander))
- 최신판은 2026년 10월 29일에 나온 11.58.1이며 보안 업데이트다. ([변경 내역](https://www.ghisler.com/whatsnew.htm))
- 가격은 42유로(부가세 별도)이고 30일간 시험할 수 있다. 등록하면 이후 업데이트가 무료이며, 공식 페이지는 이 정책이 "별도 공지 전까지" 적용된다고 적고 있다. ([주문 페이지](https://ghisler.com/order.htm))

### 2.2 인기 이유

| 이유 | 확인한 근거 | 새 제품에 주는 의미 |
|---|---|---|
| 원본과 대상을 동시에 본다 | [PCWorld 필자](https://www.pcworld.com/article/2791631/a-new-pc-doesnt-feel-like-home-until-ive-installed-this-app.html)는 새 PC마다 설치하는 이유로 2패널 화면을 먼저 꼽았다 | 2패널을 기본 화면으로 둔다 |
| 별도 프로그램이 필요 없다 | 같은 필자는 내장 FTP와 일괄 이름 변경을 이유로 들었다. 압축 해제는 Windows가 지원하면서 중요도가 낮아졌다고 했다 | 모든 기능을 다시 만들지 않고 지금 쓰이는 기능부터 고른다 |
| 한 번 사면 계속 쓴다 | 같은 필자가 "한 번 내고 다시 내지 않는다"는 점을 장점으로 적었다 | 구독만 제공하면 기존 사용자의 반발이 예상된다(추정) |
| 화면이 바뀌지 않는다 | [Hacker News 사용자](https://brianlovin.com/hn/45271481)는 "동의 없이 바뀌지 않는 안정된 화면"을 가치로 꼽았다 | AI가 메뉴나 배치를 임의로 바꾸지 않게 한다 |
| Norton Commander의 조작법을 이어받았다 | 같은 토론에서 폴란드 게임 회사 3곳의 직원 대부분이 썼다는 경험담과, Norton Commander 경험이 없으면 정착하기 어려웠다는 의견이 함께 나왔다 | 기존 단축키를 지원하되 처음 쓰는 사람을 위한 안내도 필요하다 |
| 플러그인으로 넓힐 수 있다 | [플러그인 목록 사이트](https://totalcmd.net/)에 주요 4종이 862개 등록돼 있다(Lister 271, Packer 218, File System 192, Content 181) | 확장 기능을 초기 설계에 넣는다 |

### 2.3 근거의 한계

사용자 수나 기능별 사용률을 밝힌 공식 통계는 찾지 못했다. [G2 평점](https://www.g2.com/products/ghisler-software-gmbh-total-commander/reviews)은 5.0이지만 리뷰가 5개뿐이다. 위 표는 기사와 커뮤니티 글에서 반복된 내용을 정리한 것이므로 숙련 사용자의 의견에 치우쳐 있다. 개발 초기에 실제 사용자 15명 정도를 인터뷰해 보완해야 한다.

## 3. UI/UX 분석

### 3.1 장점과 계승 방법

| 장점 | 작업에 주는 효과 | 새 제품의 적용 |
|---|---|---|
| 활성 패널이 원본, 반대쪽이 대상 | 복사할 위치를 매번 고르지 않아도 된다 | 같은 규칙을 쓰고, AI에게도 "왼쪽", "반대쪽 폴더"라는 표현이 통하게 한다 |
| F3 보기, F4 편집, F5 복사, F6 이동, F7 새 폴더, F8 삭제 | 마우스로 옮겨 가지 않고 작업한다 | 기본 키로 제공하고 macOS용 키 배치를 따로 둔다 |
| 패널마다 탭, 하단 명령줄 | 여러 폴더를 오가며 명령을 바로 실행한다 | 명령줄을 자연어 입력에도 쓴다 |
| 압축 파일을 폴더처럼 연다 | 풀지 않고 내용을 확인하고 복사한다 | ZIP부터 지원하고 형식을 늘린다 |
| 빠른 보기 패널 | 파일을 열지 않고 내용을 확인한다 | 문서 요약을 같은 자리에 선택 기능으로 넣는다 |
| 선택 결과가 눈에 보인다 | 실행 전에 대상을 확인할 수 있다 | AI의 선택 결과도 패널에 똑같이 표시한다 |

효과 설명은 [공식 기능 목록](https://www.ghisler.com/featurel.htm)과 [Wikipedia의 기능 설명](https://en.wikipedia.org/wiki/Total_Commander)을 바탕으로 한 해석이다.

### 3.2 약점과 개선 방법

| 약점 | 근거 | 개선 방법 |
|---|---|---|
| 기능을 찾기 어렵다 | [공식 포럼](https://ghisler.ch/board/viewtopic.php?p=413685)에서 한 사용자가 발견하기 어려운 점을 큰 문제로 지적하고 명령 팔레트를 제안했다 | 모든 명령을 검색하는 명령 팔레트를 만들고 단축키를 함께 보여 준다 |
| 예제가 담긴 문서가 부족하다 | 같은 글에서 자세한 예제 문서가 없다는 의견이 나왔다 | 프로그램 안에서 기능 사용법을 질문할 수 있게 한다 |
| 화면이 오래돼 보인다 | [2006년 리뷰](https://www.smallbusinesscomputing.com/software/total-commander-file-management-power-behind-a-beastly-exterior/)와 [2026년 비교 글](https://x-filer.com/blog/total-commander-alternatives/)이 모두 지적했다. 뒤의 글은 경쟁사가 썼다 | 정보 밀도는 유지하고 글꼴, 간격, 어두운 테마, 고해상도 표시를 새로 설계한다 |
| 데스크톱판은 Windows 전용이다 | [같은 비교 글](https://x-filer.com/blog/total-commander-alternatives/) | 처음부터 세 운영체제에서 빌드하고 시험한다 |

### 3.3 화면 구성안

```text
┌ 탭: 프로젝트 │ 다운로드 ─────────┬ 탭: 보관함 │ NAS ──────────────┐
│ C:\Work\2026                    │ D:\Archive                      │
│ 이름              크기   수정일 │ 이름              크기   수정일 │
│ 계약서_A사.pdf    1.2MB  12-20  │ 2024\                           │
│ 견적서.xlsx       84KB   12-18  │ 2025\                           │
├─────────────────────────────────┴─────────────────────────────────┤
│ 작업 계획: 폴더 3개 생성, 파일 42개 이동, 삭제 없음               │
│ [변경 내용 보기]  [항목별 제외]  [실행]  [취소]                   │
├───────────────────────────────────────────────────────────────────┤
│ > 작년 계약서를 거래처별로 반대쪽 폴더에 정리해 줘                │
├───────────────────────────────────────────────────────────────────┤
│ F3 보기  F4 편집  F5 복사  F6 이동  F7 새 폴더  F8 삭제           │
└───────────────────────────────────────────────────────────────────┘
```

**화면 원칙**

- 채팅창을 주 화면으로 삼지 않는다. 자연어 입력은 하단 명령줄에서 받고 결과는 파일 패널에 표시한다.
- AI를 꺼도 모든 파일 관리 기능을 쓸 수 있다.
- 작업 계획 영역은 계획이 있을 때만 나타난다.
- 삭제, 덮어쓰기, 이름 충돌은 색과 함께 글자와 아이콘으로 표시한다. 색을 구분하기 어려운 사용자도 알아볼 수 있어야 한다.
- 화면 낭독기와 키보드만으로 모든 작업을 할 수 있게 한다.

## 4. 사용자가 주목한 기능과 기술

"AI 적용"은 해당 기능에 AI를 붙일 가치가 있는지에 대한 판단이다. 우선순위는 P0이 첫 공개 버전, P1이 1.0, P2가 이후 버전이다.

| 기능 | 사용자가 언급한 가치 | AI 적용 | 우선순위 |
|---|---|---|---|
| 일괄 이름 변경 | PCWorld와 Hacker News 토론 [1](https://news.ycombinator.com/item?id=39075316), [2](https://brianlovin.com/hn/45271481)에서 모두 언급 | 높음. 말로 규칙을 만들고 결과를 표로 확인 | P0 |
| 작업 대기열 | [디스크에 동시에 부담을 주지 않는다는 평가](https://brianlovin.com/hn/45271481) | 낮음. 안정성이 우선 | P0 |
| 복사 이어 하기 | [부분 복사된 파일을 확인하고 이어 간다는 평가](https://news.ycombinator.com/item?id=39075316) | 없음 | P1 |
| 큰 파일 보기(Lister) | [큰 로그를 빠르게 넘긴다는 평가](https://news.ycombinator.com/item?id=39075316), [크기 제한 없음](https://www.ghisler.com/featurel.htm) | 중간. 선택한 부분만 요약 | P0 보기, P1 요약 |
| 검색 | 이름, 크기, 날짜, 내용, 압축 파일 내부 검색을 [공식 지원](https://www.ghisler.com/featurel.htm) | 높음. 의미 검색과 결합 | P0 |
| 폴더 비교와 동기화 | [공식 기능](https://www.ghisler.com/featurel.htm)이며 [리뷰](https://www.smallbusinesscomputing.com/software/total-commander-file-management-power-behind-a-beastly-exterior/)에서도 장점으로 언급 | 중간. 차이점 설명 | P1 |
| 압축 파일 탐색 | 공식 기능 | 낮음 | P0 ZIP, P1 7z·TAR·RAR 읽기 |
| FTP/SFTP 접속 | PCWorld 필자가 웹사이트 관리에 사용 | 낮음 | P1 SFTP, P2 FTP·S3·WebDAV |
| 중복 파일 찾기 | [이미지 중복 검색이 언급됨](https://news.ycombinator.com/item?id=39075316) | 중간. 비슷한 문서 묶기 | P1 |
| 플러그인 | [형식 4종](https://www.ghisler.ch/wiki/index.php/Plugins): 압축, 원격 파일 시스템, 보기, 속성 | 높음. AI가 쓸 수 있는 도구로 확장 | P1 |

기술 면에서 참고할 제품으로는 파일 이름 검색기 Everything이 있다. 공식 FAQ에 따르면 [파일 100만 개의 이름을 약 1분에 색인하고 메모리는 약 100MB](https://ftp.voidtools.com/en-uk/faq)를 쓴다. 단, NTFS 색인에는 관리자 권한이나 별도 서비스가 필요하다.

## 5. 시장과 경쟁 제품

### 5.1 파일 관리자

| 제품 | 운영체제 | 가격 | AI | 참고할 점 |
|---|---|---|---|---|
| Total Commander | Windows | 42유로 | 공식 기능 소개에서 찾지 못함 | 조작법과 기능 범위의 기준 |
| [Double Commander](https://x-filer.com/blog/total-commander-alternatives/) | Windows, macOS, Linux | 무료, GPL-2.0 | 조사한 자료에 없음 | 세 운영체제를 지원하는 가장 가까운 무료 대안. [2026년 7월 1.2판](https://alternativeto.net/news/2026/7/double-commander-1-2-brings-support-for-high-dpi-cloud-providers-jpeg-xl-gtk-3-and-more/) 공개 |
| [Final Commander](https://tmnb.nl/finalcommander/) | Windows, macOS | 개인 무료, AI는 사용량만큼 충전 | 계획, 승인, 실행 취소 | **가장 직접적인 경쟁 제품** |
| [X-Filer](https://x-filer.com/) | Windows, macOS, Linux | 무료, Pro 연 29달러 | 월 300회 AI 도우미 | 클라우드와 Git 연결. 1.0 베타 |
| [File Pilot](https://windowsforum.com/news/file-pilot-beta-for-windows-7-11-fast-filename-search-limits-and-licensing.456290/) | Windows | 베타 무료. 정식판은 50달러와 250달러로 알려짐 | 조사한 자료에 없음 | 2.46MB 설치 파일, 다운로드 40만 회 이상 |
| [Directory Opus](https://x-filer.com/blog/total-commander-alternatives/) | Windows | 89호주달러 | 조사한 자료에 없음 | 스크립트와 세부 설정 |
| [Spacedrive](https://github.com/spacedriveapp/spacedrive) | macOS, Linux. Windows는 명령줄 시험판 | 무료, Apache-2.0 | 내장 AI 없이 MCP 서버 제공 | GitHub 별 약 3만 9,700개 |

macOS용 오픈소스 [Pairfinder](https://github.com/OmniMCP-AI/pairfinder)도 AI 제안, 승인, MCP 서버를 계획하고 있으나 조회 당시 구현을 시작하지 않은 상태였다. Windows용 [The File Ninja](https://github.com/sandeberger/TheFileNinjaRS)는 검색 결과에 모든 작업을 되돌릴 수 있는 Rust + GPUI 제품으로 소개돼 있다. 접속 제한 때문에 본문은 확인하지 못했다.

**Spacedrive에서 배울 점.** [한 리뷰](https://doolpa.com/article/spacedrive)에 따르면 200만 달러 투자와 12명 규모의 팀으로 시작했지만 첫 버전은 기술 부채로 중단됐고, 약속한 기기 간 동기화도 내놓지 못했다. 파일 1만 5,000개가 넘는 폴더를 다루기 어려웠다는 보고도 있다. 이 내용은 리뷰 한 곳에만 근거한다. 우리는 기기 간 동기화를 범위에서 빼고 큰 폴더 성능을 첫 시제품에서 확인한다.

### 5.2 운영체제와 AI 정리 도구

| 구분 | 확인한 내용 | 남아 있는 틈 |
|---|---|---|
| Windows 의미 검색 | Copilot+ PC가 필요하며 [6개 언어에 최적화](https://www.microsoft.com/en-us/windows/learning-center/find-files-fast-with-improved-search)돼 있다. 목록에 한국어는 없다 | 일반 PC, 한국어 문서 |
| Windows 에이전트 기능 | [파일 탐색기 MCP 커넥터](https://learn.microsoft.com/en-us/windows/ai/mcp/overview)가 시험판이다. 에이전트는 문서, 다운로드 등 [6개 기본 폴더](https://support.microsoft.com/en-us/windows/ai/ai-features/experimental-agentic-features)에 동의를 받아 접근한다 | 다른 드라이브와 원격 저장소, 다른 운영체제 |
| macOS Siri AI | [Finder 정리를 지원하고 한국어도 지원](https://pirkkaraisanen.com/blog/what-siri-ai-can-do-finder-apple-photos-macos-27-3/)한다. Apple silicon이 필요하고 클라우드 처리에는 하루 한도가 있다 | 정확한 파일 이름 검색, 다른 운영체제 |
| [The Drive AI](https://thedrive.ai/blog/best-ai-file-organizer-2026) | 내용에 따라 이동, 이름 변경, 태그를 처리한다. 월 19.99달러부터이며 AI 처리에 인터넷이 필요하다 | 오프라인 처리, 키보드 중심 작업 |

### 5.3 제품의 위치

계획 확인과 실행 취소만으로는 Final Commander와 구분되지 않는다. 다음 네 가지를 함께 제공하는 것을 목표로 한다. 조사한 제품 중 네 가지를 모두 갖췄다고 확인된 것은 없었다. 다만 모든 제품을 직접 설치해 본 것은 아니다.

1. Windows, macOS, Linux에서 같은 조작법과 설정 파일을 쓴다.
2. 색인과 의미 검색은 기본적으로 사용자 컴퓨터 안에서 처리한다.
3. 한국어 파일 이름과 문서 검색 품질을 별도로 측정하고 관리한다.
4. 외부 AI 에이전트가 이 프로그램의 확인, 기록, 복구 절차를 거쳐 파일을 다루게 한다.

### 5.4 주요 사용자(가정)

| 사용자 | 자주 하는 일 | 필요한 기능 |
|---|---|---|
| 기존 Total Commander 사용자 중 macOS나 Linux도 쓰는 사람 | 대량 복사, 이름 변경, 비교 | 같은 단축키, 빠른 반응 |
| AI 코딩 도구를 쓰는 개발자 | 에이전트가 바꾼 파일 확인 | MCP 서버, 작업 기록, 복구 |
| 문서를 많이 다루는 사무직과 연구자 | 이름이 기억나지 않는 문서 찾기, 정리 | 의미 검색, 정리 계획, 오프라인 처리 |

첫 버전은 앞의 두 집단에 맞춘다. 새 프로그램을 직접 설치하고 의견을 줄 가능성이 높다고 보기 때문이다(추정).

## 6. 제품 기능

### 6.1 AI 기능

| 기능 | 예시 | 처리 위치 | 시기 |
|---|---|---|---|
| 자연어 선택과 필터 | "이번 달에 수정한 10MB 넘는 PDF" | 로컬. 검색 조건으로 바꿔 화면에 표시 | P0 |
| 이름 변경 규칙 작성 | "날짜를 앞에 붙이고 공백은 밑줄로" | 로컬 또는 클라우드 | P0 |
| 의미 검색 | "환불 조건이 나온 계약서" | 로컬 | P0 |
| 정리 계획 | "다운로드 폴더를 용도별로 나눠 줘" | 로컬 또는 클라우드 | P0 |
| 요약과 질문 | 선택한 문서 3개의 차이 설명 | 로컬 또는 클라우드 | P1 |
| MCP 서버 | 외부 에이전트가 검색하고 작업 계획을 제출 | 로컬 | P1 |
| 반복 작업 저장 | 승인한 계획을 규칙으로 저장 | 로컬. 실행할 때는 AI를 부르지 않음 | P1 |
| 폴더 감시 자동 정리 | 새 파일이 오면 규칙 적용 | 로컬 | P2 |

크기, 날짜, 확장자처럼 정확한 조건은 일반 검색으로 처리한다. AI는 문장을 조건으로 바꾸는 데만 쓴다. 결과가 매번 같고 비용도 줄어든다.

### 6.2 첫 버전에서 뺄 것

기기 간 동기화, 모바일 앱, 팀 공유, 자체 클라우드 저장소, 기존 Total Commander 플러그인 직접 실행, 사용자 확인 없는 자동 삭제는 만들지 않는다.

## 7. AI 작업의 안전 설계

### 7.1 참고한 사고

아래는 언론이나 사고 데이터베이스에 실린 사용자 주장이며, 해당 매체가 독립적으로 검증했다고 밝힌 것은 아니다.

| 보고된 사고 | 알려진 원인 | 설계에 넣을 대책 |
|---|---|---|
| [Google Antigravity가 D 드라이브 전체를 삭제](https://www.tomshardware.com/tech-industry/artificial-intelligence/googles-agentic-ai-wipes-users-entire-hard-drive-without-permission-after-misinterpreting-instructions-to-clear-a-cache-i-am-deeply-deeply-sorry-this-is-a-critical-failure-on-my-part)(2025년 12월 보도) | 프로젝트 폴더 대신 드라이브 최상위를 지정했고 휴지통을 거치지 않음 | 드라이브 최상위, 홈, 시스템 폴더를 대상으로 한 변경 차단 |
| [Claude Code가 사용 중인 파일 약 4만 8,000개를 삭제](https://techradar.com/pro/security/i-broke-something-a-claude-code-ai-agent-deleted-48-000-files-in-just-over-100-seconds-then-apologized-for-doing-so)(2026년 9월 보도) | Windows 정션을 따라가 원본을 삭제 | 링크와 정션을 따라가지 않고 링크 자체만 처리 |
| [Claude Cowork가 가족 사진 폴더를 삭제](https://incidentdatabase.ai/entities/claude-cowork/)(2026년 2월) | 바탕화면 정리 중 터미널 명령으로 삭제. 이후 iCloud로 복구했다고 함 | AI에 셸 명령 권한을 주지 않고 휴지통 이동만 허용 |

### 7.2 처리 순서

```mermaid
flowchart LR
  A[사용자 요청] --> B[AI가 작업 계획 작성]
  X[외부 에이전트] -->|MCP| C
  B --> C[규칙 검사]
  C -->|위반| R[거절하고 이유 표시]
  C -->|통과| D[변경 내용 미리보기]
  D --> E{사용자 승인}
  E -->|취소| Z[종료]
  E -->|승인| F[실행 직전 파일 상태 재확인]
  F --> G[작업 엔진 실행]
  G --> H[작업 기록 저장]
  H --> I[실행 취소 가능]
```

### 7.3 반드시 지킬 규칙

1. AI 모델은 파일 시스템과 셸에 직접 접근하지 않는다. 정해진 형식의 계획만 낼 수 있다.
2. 계획에 쓸 수 있는 동작은 폴더 생성, 복사, 이동, 이름 변경, 휴지통 이동, 태그뿐이다. 영구 삭제는 사람이 직접 하는 메뉴에만 둔다.
3. 사용자가 고른 폴더 밖은 변경할 수 없다. 검사는 AI 지시문이 아니라 작업 엔진 코드가 한다.
4. 실행 직전에 파일 크기와 수정 시각을 다시 확인한다. 계획을 만든 뒤 바뀐 파일은 건너뛰고 알린다.
5. 파일 100개 이상을 바꾸거나 휴지통 이동이 있으면 개수를 다시 보여 주고 한 번 더 확인한다(기준값은 목표).
6. 문서 안의 문장은 명령으로 취급하지 않는다. Microsoft도 문서에 숨은 악성 문구가 [에이전트의 지시를 덮어쓸 수 있다](https://support.microsoft.com/en-us/windows/ai/ai-features/experimental-agentic-features)고 경고한다. 문서를 읽은 AI 작업에는 인터넷 전송 도구를 주지 않는다.
7. MCP 도구에 붙은 "읽기 전용" 같은 표시는 참고 정보로만 쓴다. MCP 공식 블로그도 이 표시가 [강제 수단이 아니다](https://blog.modelcontextprotocol.io/posts/2026-03-16-tool-annotations/)라고 설명한다.

### 7.4 실행 취소의 범위

"모든 작업을 되돌릴 수 있다"고 안내하지 않는다. 작업별로 가능한 범위를 화면에 표시한다.

| 작업 | 되돌리기 | 조건 |
|---|---|---|
| 이름 변경, 같은 드라이브 안 이동 | 가능 | 이후 다른 프로그램이 파일을 바꾸지 않은 경우 |
| 복사 | 가능 | 새로 만든 사본을 휴지통으로 이동 |
| 드라이브 사이 이동 | 가능 | 복사본 검증 뒤 원본을 휴지통으로 이동하므로 여유 공간 필요 |
| 덮어쓰기 | 조건부 | 기존 파일을 먼저 보관한 경우 |
| 네트워크, 원격 서버의 삭제 | 보장 안 됨 | 휴지통이 없을 수 있어 실행 전에 경고 |

### 7.5 개인정보

- 기본값은 로컬 처리다. 클라우드 AI는 사용자가 켠 경우에만 쓴다.
- 보내기 전에 파일 이름, 본문 등 전송할 항목과 분량을 보여 준다.
- `.env`, SSH 키, 암호 저장소, 인증서는 색인과 전송에서 기본 제외한다.
- API 키는 Windows 자격 증명 관리자, macOS 키체인, Linux Secret Service에 보관한다.
- 색인은 언제든 지울 수 있고 폴더별로 제외할 수 있다.

## 8. 기술 선택지 비교

### 8.1 화면 프레임워크

| 선택지 | 장점 | 단점과 위험 | 판단 |
|---|---|---|---|
| **Tauri 2 + Rust** | [한 개발자의 측정](https://dev.to/gethopp/tauri-vs-electron-performance-bundle-size-and-the-real-trade-offs-1el4)에서 앱 크기 8.6MiB, 창 6개 메모리 약 172MB. 웹 화면 기술과 Rust를 함께 쓴다 | 운영체제마다 [웹뷰가 다르다](https://v2.tauri.app/reference/webview-versions/). Linux에서는 [NVIDIA 환경의 빈 화면과 깜빡임](https://v2.tauri.app/develop/debug/linux-graphics/)이 알려져 있다 | **1순위** |
| **GPUI Kit + Rust** | [수십만 행의 가상 스크롤 표](https://raw.githubusercontent.com/longbridge/gpui-kit/main/README.md)를 제공한다고 밝힘. Apache-2.0 | 자료와 경험자가 적다(추정). 한글 입력과 접근성을 직접 확인해야 한다 | **대안** |
| Electron | 같은 Chromium을 써서 화면 차이가 작다. 개발 자료가 많다 | 같은 측정에서 244MiB, 약 409MB. 가벼움을 중시하는 사용자에게 불리하다(추정) | 제외 |
| Qt 6 (C++) | 데스크톱 기능이 성숙하고 Linux 지원이 좋다(추정) | LGPL은 [재링크 허용과 소스 제공 의무](https://www.qt.io/licensing/open-source-lgpl-obligations?hsLang=ko-kr)가 있다. 소기업용 상용 라이선스는 [연 618달러부터이며 매출 등 조건](https://www.qt.io/pricing/qt-for-small-business?hsLang=en)이 있다 | C++ 숙련자가 있으면 재검토 |
| Avalonia 12 (.NET) | [Windows, macOS, Linux 지원](https://avaloniaui.net/blog/avalonia-12), C# 생산성 | 핵심 부품인 TreeDataGrid가 [유료 라이선스](https://www.nuget.org/packages/Avalonia.Controls.TreeDataGrid/)를 요구한다 | C# 팀이면 재검토 |
| Flutter | 화면을 직접 그려 운영체제 간 모양이 같다 | 데스크톱 관리 주체가 2026년에 [Canonical로 바뀌었고](https://www.omgubuntu.co.uk/2026/05/flutter-desktop-canonical-maintained) 다중 창 지원 상태를 더 확인해야 한다 | 제외 |

위 측정은 기본 예제 앱을 MacBook Pro 한 대에서 한 번 실행한 값이다. 시작 시간은 Tauri와 Electron 사이에 의미 있는 차이가 없었다. 실제 파일 관리자 성능은 시제품으로 판단한다.

**결정 방법.** 파일 작업, 검색, AI 기능은 화면과 분리된 Rust 라이브러리로 만든다. 첫 6주 동안 Tauri로 시제품을 만들어 8.5절의 기준을 측정한다. 큰 폴더 스크롤이나 키 입력 지연이 기준에 못 미치면 GPUI로 화면만 교체한다.

### 8.2 AI 모델 연결

| 방식 | 개인정보 | 품질과 속도 | 비용 | 판단 |
|---|---|---|---|---|
| 로컬 모델만 | 외부 전송 없음 | 사용자 PC 성능에 좌우됨 | 호출 비용 없음 | 단독으로는 부족(추정) |
| 클라우드만 | 문서 일부가 전송됨 | 품질이 안정적임(추정) | 사용량에 비례 | 오프라인 사용 불가 |
| **혼합** | 기본은 로컬, 선택 시 전송 | 작업 난이도에 따라 선택 | 사용자가 조절 | **권장** |

- 의미 검색용 모델 후보는 EmbeddingGemma 계열이다. 첫 버전은 [100개 이상 언어로 학습했고 양자화하면 메모리를 200MB 미만](https://developers.googleblog.com/en/introducing-embeddinggemma/)으로 쓴다. 후속 [EmbeddingGemma 2는 7억 4,000만 매개변수, Apache 2.0](https://ai.google.dev/gemma/docs/embeddinggemma?hl=en)이다. 한국어 품질은 직접 시험해야 한다.
- 문장을 이해하고 계획을 만드는 로컬 모델 후보는 Gemma 4 E2B·E4B와 Qwen 3.5 4B다. [다운로드 크기는 3.3~6.6GB이고 Apache 2.0](https://happymining.eu/blogs/articles/meilleur-llm-local)으로 소개돼 있다. 용량이 커서 설치 파일에 넣지 않고 필요할 때 내려받게 한다.
- 클라우드는 특정 회사에 묶이지 않도록 공통 연결 계층을 둔다.

**클라우드 비용 예시.** 문서 1,000개를 분류하고, 문서당 입력 2,000토큰과 출력 100토큰을 쓴다고 가정했다. 전체 입력은 200만, 출력은 10만 토큰이다. 단가는 [Claude 공식 가격](https://platform.claude.com/docs/en/about-claude/pricing)을 썼다.

| 모델 | 100만 토큰당 입력/출력 | 1,000개 처리 비용 | 일괄 처리(50% 할인) |
|---|---|---|---|
| Claude Haiku 5.5 | $0.10 / $0.50 | $0.25 | $0.125 |
| Claude Sonnet 5.6 | $2 / $10 | $5.00 | $2.50 |

이 계산에는 다시 시도하는 비용이 빠져 있고, 다른 회사의 모델은 비교하지 않았다. 공급사는 시제품 단계에서 한국어 정리 품질과 함께 비교한다.

### 8.3 저장과 검색

| 용도 | 권장 | 이유와 주의점 |
|---|---|---|
| 파일 정보, 작업 기록 | SQLite | 서버 없이 한 파일에 저장하며 복구 절차를 만들기 쉽다 |
| 본문 단어 검색 | SQLite FTS5 | 한국어 조사와 띄어쓰기 때문에 기본 토크나이저의 품질을 시험해야 한다 |
| 의미 검색 | sqlite-vec | 세 운영체제를 지원하지만 [1.0 이전이라 호환성이 깨질 수 있다](https://github.com/asg017/sqlite-vec). 교체할 수 있게 감싼다 |
| 대안 | SQLite Vec1 | [SQLite 측 확장, 현재 0.8](https://sqlite.org/vec1/doc/trunk/doc/vec1.md) |

문서 10만 개를 평균 5조각으로 나누고 조각마다 256차원 벡터를 저장하면 원본 벡터는 약 512MB다(50만 × 256 × 4바이트). 8비트로 줄이면 약 128MB다. 파일 개수와 조각 수는 가정이며, 본문 색인과 부가 정보 용량은 별도다.

검색은 파일 이름, 본문 단어, 의미 검색 결과를 합쳐 순위를 정한다. 검색 결과에는 일치한 문장을 함께 표시해 사용자가 이유를 확인할 수 있게 한다.

### 8.4 확장 기능

| 방식 | 장점 | 단점 | 판단 |
|---|---|---|---|
| Total Commander 플러그인 직접 실행 | 기존 자산을 쓴다 | Windows용 파일은 [Windows에서만 동작](https://x-filer.com/blog/total-commander-alternatives/)한다. 앱과 같은 권한으로 실행된다 | 첫 버전 제외 |
| **WebAssembly 플러그인** | 한 번 만들어 세 운영체제에서 쓰고 권한을 제한할 수 있다. [Extism](https://github.com/extism/extism)은 Rust, JS, Python 등을 지원하며 BSD-3-Clause다 | 새 생태계를 만들어야 한다 | **보기, 속성, 압축용으로 권장** |
| **MCP** | AI 도구와 연결하기 쉽다 | 빠른 파일 목록 표시에는 맞지 않는다(추정) | **외부 AI 연동용으로 권장** |

공식 MCP 파일 시스템 서버는 삭제와 덮어쓰기에 [휴지통이나 실행 취소가 없다](https://unpkg.com/@modelcontextprotocol/server-filesystem@2.5.0/README.md)고 밝히고 있다. 우리 MCP 서버가 휴지통, 작업 기록, 미리보기를 제공하면 개발자가 바꿔 쓸 이유가 된다.

### 8.5 구조와 성능 기준

```mermaid
flowchart TB
  UI[화면: 2패널, 명령줄, 계획 확인] --> API[공통 명령 API]
  MCP[MCP 서버] --> API
  CLI[명령줄 도구] --> API
  API --> POL[권한과 규칙 검사]
  POL --> OPS[작업 엔진과 대기열]
  API --> SEARCH[색인과 검색]
  API --> AI[AI 연결 계층]
  OPS --> VFS[파일 시스템 계층]
  OPS --> LOG[(작업 기록)]
  VFS --> LOCAL[로컬 / 압축 / SFTP]
  SEARCH --> DB[(SQLite)]
  AI --> LM[로컬 모델]
  AI --> CM[클라우드 모델]
```

아래 값은 모두 목표이며, 시제품에서 측정한 뒤 확정한다. 기준 PC는 메모리 16GB와 NVMe SSD를 갖춘 일반 노트북이다.

| 항목 | 목표 |
|---|---|
| 앱 시작 후 조작 가능까지 | 1초 이하 |
| 파일 10만 개 폴더의 첫 화면 | 0.3초 이하 |
| 키를 누른 뒤 커서 이동 | 95%가 50ms 이하 |
| 색인된 파일 이름 100만 개 검색 | 0.1초 이하 |
| AI를 끈 상태의 메모리 | 250MB 이하 |
| 복사 속도 | 운영체제 기본 복사의 90% 이상 |
| 의미 검색 | 한국어·영어 질문 200개에서 정답이 상위 5개에 드는 비율 80% 이상 |
| 안전 시험 | 허용 폴더 밖 변경 0건 |

### 8.6 운영체제별 주의점

| 운영체제 | 주의점 | 대응 |
|---|---|---|
| Windows | 260자 넘는 경로, 정션, 잠긴 파일, OneDrive의 미다운로드 파일 | 색인할 때 클라우드 파일을 자동으로 내려받지 않는다 |
| Windows 배포 | Azure Artifact Signing은 [조직은 미국·캐나다·EU·영국, 개인은 미국·캐나다만](https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options) 가능하다. OV 인증서는 연 150~300달러이며 초기 경고가 뜰 수 있다 | 한국에서 배포한다면(가정) Microsoft Store MSIX와 OV 인증서를 함께 검토한다 |
| macOS | App Store 앱은 [전체 디스크 접근 권한을 받아도 샌드박스 제한](https://developer.apple.com/forums/thread/807142)을 벗어나지 못한다 | App Store 밖에서 공증 후 직접 배포한다. 개발자 프로그램은 [연 99달러](https://developer.apple.com/support/enrollment) |
| 한글 파일 이름 | APFS와 NTFS는 [이름의 자모 표기 방식(NFC/NFD)을 바꾸지 않고 저장](https://dev.to/diskbee/ntfs-does-not-normalize-unicode-filenames-a-macos-nfcnfd-test-11hc)해 이동 후 자모가 분리돼 보일 수 있다 | 검색은 표기 방식과 관계없이 처리하고, 이름을 합치는 기능은 충돌 검사 후 제공한다 |
| Linux | 배포판마다 웹뷰 버전과 휴지통 동작이 다르다 | 공식 지원 배포판을 2종으로 제한한다 |

## 9. 개발 계획

개발자 2명과 디자이너 0.5명이 참여한다고 가정했다. 실제 인원이 정해지면 다시 계산해야 한다.

| 단계 | 기간 | 만들 것 | 다음 단계로 가는 조건 |
|---|---|---|---|
| 0. 검증 | 6주 | Tauri 시제품, 작업 계획 형식, 한국어 검색 시험, 사용자 15명 인터뷰 | 큰 폴더와 키 반응 기준 충족. 인터뷰 대상 중 8명 이상이 시험판 사용 의사를 밝힘 |
| 1. 파일 관리자 알파 | 16주 | 2패널, 탭, 단축키, 복사 대기열, 이름 변경, ZIP, 보기, 작업 기록과 실행 취소 | 개발팀이 4주간 기본 파일 관리자로 사용. 데이터 손실 0건 |
| 2. AI 베타 | 12주 | 자연어 선택, 이름 변경, 의미 검색, 정리 계획. Windows와 macOS 공개 베타 | 안전 시험 통과. 베타 사용자의 4주 유지율 25% 이상(목표) |
| 3. 정식판 1.0 | 10주 | MCP 서버, SFTP, 폴더 비교, WebAssembly 플러그인, Linux, 결제, 서명 배포 | 치명적 오류 0건, 설치와 업데이트 시험 통과 |

- 전체 기간은 44주, 약 10개월이다.
- 투입 인력은 2.5명 × 약 10.2개월로 약 25인월이다(추정). 인건비는 월 단가를 곱해 산출한다.
- 인건비를 뺀 고정비는 Apple 개발자 프로그램 연 99달러, Windows OV 인증서 연 150~300달러가 확인됐다. 시험용 기기, 웹사이트, 세금과 법률 검토 비용은 포함하지 않았다.
- 1단계를 마칠 때까지 AI 기능을 공개하지 않는다. 기본 파일 작업이 불안정하면 AI 기능도 믿고 쓸 수 없기 때문이다.

### 시험 방법

- 임의로 만든 폴더 구조에서 복사, 이동, 취소를 반복해 파일 내용과 개수를 비교한다.
- 실행 중 강제 종료, 디스크 부족, 네트워크 끊김, 권한 오류를 일으켜 복구를 확인한다.
- 드라이브 최상위 지정, 정션, 경로 우회, 문서에 숨긴 악성 지시를 안전 시험에 넣는다.
- 세 운영체제에서 코드 변경 때마다 자동 시험을 실행한다.

## 10. 수익 모델

| 방식 | 장점 | 단점 | 판단 |
|---|---|---|---|
| 전체 유료 | 구조가 단순하다 | 무료인 Double Commander, Final Commander와 경쟁하기 어렵다(추정) | 제외 |
| 구독만 제공 | 매출이 반복된다 | 1회 구매를 장점으로 보는 사용자층과 맞지 않는다 | 제외 |
| **무료 + Pro 1회 구매** | 시험해 보기 쉽고 기존 사용자에게 익숙하다 | 장기 유지 비용을 신규 판매로 충당해야 한다 | **권장** |
| AI 사용량 판매 | 쓰는 만큼 받는다 | 결제, 환불, 악용 대응이 필요하다 | 1.0 이후 검토 |

권장 구성은 다음과 같다.

- **무료:** 2패널 파일 관리 전체, 파일 이름 검색, 기본 이름 변경, 실행 취소, 개인 API 키 연결
- **Pro 49달러(가정):** 의미 검색, 정리 규칙 저장, MCP 서버의 쓰기 기능, 원격 접속. 1년 업데이트를 포함하고 이후에도 구매한 버전은 계속 사용
- 안전 확인과 실행 취소는 유료로 나누지 않는다.

가격은 Total Commander 42유로, X-Filer Pro 연 29달러, File Pilot 정식판 예상가 50달러를 참고했다. 공개 베타에서 지불 의사를 조사해 확정한다.

## 11. 위험과 대응

| 위험 | 가능성 | 영향 | 대응 |
|---|---|---|---|
| 운영체제가 같은 기능을 무료로 제공 | 높음 | 높음 | 여러 운영체제, 원격 저장소, 키보드 작업, 외부 에이전트 연동에 집중한다 |
| Final Commander 등 앞선 제품과 비슷해짐 | 높음 | 높음 | 0단계에서 직접 설치해 비교하고, 5.3절의 네 가지가 실제로 필요한지 인터뷰로 확인한다 |
| 데이터 손실 | 중간 | 매우 높음 | 7장의 규칙, 반복 시험, 단계적 공개 |
| 개발 범위가 커짐 | 높음 | 높음 | 6.2절의 제외 목록을 유지하고, 추가할 기능이 있으면 같은 크기의 기능을 뺀다 |
| 웹뷰 성능 부족 | 중간 | 높음 | 6주 시점에 기준값으로 판단하고 GPUI로 전환한다 |
| 로컬 AI가 저사양 PC에서 느림 | 높음 | 중간 | 의미 검색만 기본으로 쓰고 큰 모델은 선택 설치로 둔다 |
| 상표 분쟁 | 중간 | 중간 | "Total Commander"가 들어간 이름으로 출시하지 않는다. 원제품도 상표 문제로 이름을 바꾼 적이 있다. 출시 전에 상표를 조사한다 |
| 오픈소스 라이선스 위반 | 낮음 | 높음 | GPL인 Double Commander의 코드를 복사하지 않고, 의존 라이브러리의 라이선스를 자동 검사한다 |

가능성과 영향은 조사 내용을 바탕으로 한 판단이다.

## 12. 결정이 필요한 사항

| 결정할 내용 | 권장 | 결정 시점 | 달라지는 점 |
|---|---|---|---|
| 개발 인원과 예산 | 개발자 2명, 디자이너 0.5명 | 0단계 시작 전 | 1명이라면 1.0 범위에서 SFTP, 플러그인, Linux를 뒤로 미룬다 |
| 소스 공개 여부 | 작업 엔진과 MCP 서버는 공개, 앱은 비공개 | 0단계 종료 | 안전 검증을 받기 쉬워지지만 복제 위험이 생긴다 |
| 첫 사용자층 | 기존 2패널 사용자와 개발자 | 인터뷰 후 | 사무직을 우선하면 화면과 기본 기능을 더 단순하게 바꿔야 한다 |

## 13. 첫 2주에 할 일

1. Final Commander, Double Commander, X-Filer를 설치하고 같은 작업 10개로 비교한다.
2. 파일 10만 개 폴더를 만들어 Tauri 목록 화면의 스크롤과 키 반응을 측정한다.
3. 작업 계획의 데이터 형식과 금지 규칙을 문서로 정한다.
4. 한국어 문서 200개와 질문 50개로 의미 검색 모델 후보를 비교한다. 0단계 안에 질문을 200개로 늘린다.
5. 인터뷰 대상자를 모으고 질문지를 만든다.

## 부록. 조사의 한계

- 경쟁 제품은 웹 자료로만 비교했고 직접 설치하지 않았다. X-Filer와 The Drive AI의 비교 글은 해당 회사가 직접 쓴 것이므로 자사 제품 평가는 근거로 쓰지 않았다.
- "조사한 자료에 없음"은 그 기능이 없다고 확인했다는 뜻이 아니다.
- Total Commander의 판매량, 사용자 수, 기능별 사용률은 공개 자료를 찾지 못했다.
- Windows 에이전트 기능의 폴더 범위와 동의 방식은 2025년 12월 5일자 안내를 따랐고, macOS Siri AI 설명은 정식 배포 전인 27.3 후보판을 다룬 글이다. 개발을 시작할 때 다시 확인해야 한다.
- 한국 시장의 규모와 국내 경쟁 제품은 조사하지 않았다.
- 상표, 개인정보, 라이선스에 관한 내용은 법률 검토를 대신하지 않는다.
