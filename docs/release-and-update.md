中文 | [English](en/release-and-update.md)

# 双平台发布与应用内更新

本文记录 Fadb 如何从同一个版本号出发,在 GitHub 与 Gitee 发布相同的 Windows 产物,以及已安装的桌面端如何发现、下载、校验并替换自身。

涉及的文件:

- [发布工作流](../.github/workflows/release.yml)
- [Gitee 发行版同步脚本](../.github/scripts/sync_gitee_release.py)
- [桌面端更新实现](../apps/fadb-desktop/src/runtime/update.rs)
- [桌面端更新状态、界面动作与替换逻辑](../apps/fadb-desktop/src/app/update.rs)
- [更新检查结果模型](../crates/fadb-domain/src/lib.rs)

## 1. 总览

```text
开发者:提升版本号 -> 提交 -> 打 vX.Y.Z 标签 -> 推送 GitHub
                                      |
                                      v
GitHub Actions: Release
  validate -> build(Windows) -> 同一份产物(exe + zip + SHA256 清单)
                                  |                         |
                                  v                         v
                         GitHub Release             GITEE_TOKEN 存在时
                         API / gh release          sync_gitee_release.py
                                                              |
                                                              v
                                                    Gitee Release + 附件
                                                              ^
                                                              |
                          (源码与标签需提前单独推送到 Gitee) ----+

已安装的 Fadb:
  并发查询 GitHub / Gitee 的 releases/latest
    -> 比较语义化版本 -> 选择主下载源和同版本的备用镜像
    -> 流式下载到 exe 同目录并计算 SHA256
    -> 下载校验清单 -> 比对摘要 -> 重命名为 .new
    -> 用户点击重启 -> 旧 exe 改名 .old -> 新 exe 就位 -> 启动新进程
```

关键点:

- **只构建一次**:Gitee 不重新编译,而是上传 GitHub Actions 构建出的同一组文件。
- **版本只有一个来源**:桌面端上报的当前版本是编译时写入的 Cargo 包版本。
- **下载有校验**:应用只提供可校验的裸 `.exe` 作为自更新入口;校验不通过会清理并尝试备用源。
- **下载有回退**:同一版本在两个平台都有可校验的二进制时,默认先 Gitee,失败后尝试 GitHub。
- **源码同步是独立步骤**:工作流只发布 Release 与附件,不会把 git 提交或标签推到 Gitee。

## 2. 发布工作流

工作流位于 [release.yml](../.github/workflows/release.yml),触发方式有两种:

1. 推送 `v*` 标签。
2. 在 GitHub Actions 手动运行 `Release`,填写已有标签(例如 `v0.9.0`)。手动运行时 `inputs.tag` 优先于 `github.ref_name`。

### 2.1 validate:版本与质量闸门

- 标签必须符合 `v` 开头的 SemVer 形式,可带预发布或构建元数据后缀。
- 去掉开头的 `v` 后,必须与 `cargo metadata --no-deps --locked` 中 `fadb` 包的版本完全一致。
- 校验 `Cargo.toml` 里的 `repository` 仍为 `https://github.com/yeqing17/fadb`。
- 版本包含 `-` 时判定为预发布,并把 `prerelease=true` 传给后续发布任务。
- 运行 `cargo fmt --all --check` 与严格的 Clippy。

因此**标签不是任意名字,也不能与 Cargo 版本不一致**,否则工作流在构建前就会失败。

### 2.2 build:生成一套产物

`build` 在 Windows runner 上使用 Rust 1.90.0:

1. `cargo test --workspace --locked`。
2. 构建 `x86_64-pc-windows-msvc` 的 release 版 `fadb.exe`。
3. 生成三个发布资产(以下以标签 `v0.9.0` 为例):

   | 文件 | 用途 |
   | --- | --- |
   | `fadb-v0.9.0-x86_64-pc-windows-msvc.exe` | 裸可执行文件,应用内自更新下载的对象 |
   | `fadb-v0.9.0-x86_64-pc-windows-msvc.zip` | 手动安装包,包含 `fadb.exe`、`README.md`、两份许可证与 `NOTICE` |
   | `fadb-v0.9.0-SHA256SUMS.txt` | 上述 zip 与 exe 的 SHA256,每行 `<hash>  <文件名>` |

4. 打开 zip 核对文件集合,防止压缩包漏文件或多文件。
5. 上传为 Actions 构建产物 `fadb-release-windows-x86_64`,保留 7 天。

自更新刻意使用裸 exe,客户端不需要解析 zip。zip 供首次安装或离线安装使用。

### 2.3 release:发布到 GitHub

`release` 下载刚生成的构建产物,使用工作流自带的 `GITHUB_TOKEN`:

- Release 已存在:用 `gh release upload --clobber` 覆盖上传三个附件。
- Release 不存在:用 `gh release create --verify-tag` 创建,自动生成发布说明;预发布版本附加 `--prerelease`。

`validate`、`build`、`release` 任一失败都会体现在工作流结果中。

### 2.4 publish-gitee:把同一组附件传到 Gitee

该 job 与 GitHub 的 `release` job 并行,都依赖 `validate` 和 `build`,下载的是**同一个 Actions 产物**。

它先检查 `secrets.GITEE_TOKEN`:

- 为空:输出 warning,设置 `enabled=false`,跳过上传步骤。GitHub 发布不受影响;从 Actions 表面看 job 仍可能是成功,需要看步骤日志才知道是跳过。
- 非空:将 token 仅通过 `GITEE_TOKEN` 环境变量交给 [sync_gitee_release.py](../.github/scripts/sync_gitee_release.py),把附件上传到 Gitee 发行版。

当前写死/默认的仓库配置:

| 项 | 值 |
| --- | --- |
| Gitee owner / repo | `yeqing_17` / `fadb` |
| GitHub owner / repo | `yeqing17` / `fadb` |
| Gitee `target_commitish` | `master` |
| 附件目录 | `dist/` |
| 发布说明来源 | `CHANGELOG.md` 中当前版本的条目 |

这里不使用 Gitee Go。构建在 GitHub Actions 完成,Gitee 侧只需要 Release API 和有效 token。

> 截至 v0.8.23 的发布运行,仓库未提供 `GITEE_TOKEN` 给 Actions,该上传步骤被跳过;v0.8.22 与 v0.8.23 的 Gitee 附件是用同一个脚本在本地通过环境变量提供 token 后上传的。配置仓库 Secret 后,后续打标签即可自动同步。

## 3. Gitee 附件上传的实现

脚本只依赖 Python 3 标准库,入口是 `.github/scripts/sync_gitee_release.py`。它调用 Gitee API v5(默认 `https://gitee.com/api/v5`),通过 `Authorization: token <GITEE_TOKEN>` 认证。

### 3.1 本地预检

在上传前完成:

1. 按标签构造三个精确文件名,要求 exe、zip 存在且非空。
2. 逐行解析校验清单:64 位十六进制摘要 + 文件名。
3. 用 `sha256_file` 以 1 MiB 分块重新计算 exe、zip 的 SHA256,与清单比对;不一致直接失败。
4. 从 `CHANGELOG.md` 中读取 `## [x.y.z]` 段落作为发布说明,不存在或为空则失败。
5. 给 Gitee 发布说明追加 GitHub Release 与 Gitee Release 的链接。

`--dry-run` 仍会做本地校验与查询,但只打印将创建/替换/上传的内容,不修改 Gitee。

### 3.2 找到或创建 Gitee 发行版

- 先 `GET /repos/{owner}/{repo}/releases/tags/{tag}`。
- 404 时 `POST /repos/{owner}/{repo}/releases`,字段包括 `tag_name`、`name`、`body`、`target_commitish`、`prerelease`。`target_commitish` 由 `--target-commitish` 传入,CI 为 `master`;预发布时 `prerelease=true`。
- 已有同标签 Release 时直接复用,**不会更新它已有的标题、正文或目标提交**。需要修正发布说明或目标提交时要先在 Gitee 处理对应 Release/标签。

POST 创建请求不自动重试,避免响应丢失后重复创建;重跑会按标签再次查询并复用。

### 3.3 替换附件并上传

1. 分页读取发行版已有附件(每页 100 个,直到不足一页)。
2. 只处理文件名等于三个目标资产的旧附件:逐个调用 `DELETE /releases/{release_id}/attach_files/{attachment_id}` 删除;其他附件保留。
3. 按 exe、zip、校验清单的顺序,向 `POST /releases/{release_id}/attach_files` 上传。每个文件由脚本自己构造 `multipart/form-data` 请求体,字段名 `file`,内容类型 `application/octet-stream`。
4. 上传超时为 600 秒;POST 上传不重试,失败由工作流报错,重跑会先清理同名附件再传。

**校验清单故意最后上传**:中途失败时宁可暂时缺少清单,也不让客户端看到一个“可下载但尚未配齐校验信息”的发布。客户端在清单缺失时不会提供应用内更新按钮。

脚本会把附件读入内存再发送 multipart 请求体,适合当前十几 MiB 的 exe;若将来显著增大,应改为流式上传。

### 3.4 服务端回读验证

上传完成后再次分页列出附件,检查:

- 三个文件名都已存在;
- Gitee 报告的每个附件大小与本地文件大小相等。

这里的回读验证的是**附件存在与大小**。摘要已在本地预检;Gitee 并未提供一个由脚本调用下载并复算哈希的步骤。客户端下载时还会再做一次端到端 SHA256 校验。

普通 GET/JSON 请求对 429、500、502、503、504 及网络错误最多尝试 3 次,按指数退避;POST 请求不重试。

### 3.5 本地手动执行

当 Actions 中无法配置 Secret 时,可以在构建完成后用同一脚本手动发布。先把三个同名文件放进 `dist/`,再执行:

```bash
GITEE_TOKEN='只通过当前进程环境提供' python3 .github/scripts/sync_gitee_release.py \
  --tag v0.9.0 \
  --assets-dir dist \
  --changelog CHANGELOG.md \
  --target-commitish master
```

可选参数:`--owner`、`--repo`、`--github-owner`、`--prerelease`、`--dry-run`、`--api-base`。不要把 token 写进命令历史、脚本、仓库或日志。

## 4. 版本同步:哪些东西必须一致

“双平台发布同一个版本”包含五层,彼此不会自动全部完成:

1. **编译版本**:根 [Cargo.toml](../Cargo.toml) 的 `workspace.package.version`;内部路径依赖声明的版本以及 `Cargo.lock` 中各 workspace 包版本要一起更新。桌面端用 `env!("CARGO_PKG_VERSION")` 把版本编译进程序。
2. **变更记录**:[CHANGELOG.md](../CHANGELOG.md) 必须有对应 `## [x.y.z] - 日期` 段落。Gitee 发布说明直接由它生成。
3. **GitHub 标签**:推送 `vX.Y.Z` 触发 Release 工作流;标签版本必须与 Cargo 中的 `fadb` 包版本一致。
4. **Gitee 源码与标签**:需要单独推送。Release 工作流的脚本不会推送 git 分支或标签。必须先把 `master` 与版本标签推到 Gitee,再让脚本创建发行版,否则 `target_commitish=master` 可能指向 Gitee 上较旧的提交。
5. **两平台 Release 与附件**:工作流自动完成 GitHub;Gitee 需要 Secret 自动完成或手动运行脚本。应用查询的是两个平台的 `/releases/latest`,只有正式发布的版本才会被当作最新版本。

推荐发布顺序:

```text
1. 更新 Cargo 各处版本、Cargo.lock、CHANGELOG,提交并测试
2. 创建带说明的标签 vX.Y.Z
3. 推送 master 与 vX.Y.Z 到 GitHub
4. 推送 master 与 vX.Y.Z 到 Gitee
5. Release 工作流构建并发布 GitHub;配置了 GITEE_TOKEN 时上传同一产物到 Gitee
6. 如 Gitee job 被跳过,下载该次构建产物到 dist/ 并对 Gitee 运行同步脚本
7. 验证两端 latest 接口、标签指向的提交和附件大小
```

需要强调的坑:

- **必须递增编译版本**。客户端只有在远端版本严格大于当前编译版本时才会提示更新;同版本重新打包不会成为升级。
- **Gitee 标签不会因为 GitHub 打标签而自动更新**。发布前应确认 Gitee 的标签指向本次提交。
- **Gitee 发行版创建后再修标签不够**。已存在 Release 时脚本不会重新指定 `target_commitish`;应先在 Gitee 修正标签/Release 的关联,再检查页面与 API。
- **Gitee 上传失败不应被误认为没有发布 GitHub**。两者是并行 job;查看 Actions 需要分别看 `release` 与 `publish-gitee` 的步骤结果和日志。

## 5. 桌面端如何检查更新

实现位于 [update.rs](../apps/fadb-desktop/src/runtime/update.rs) 的 `check_for_update`、`release evaluation/selection` 一带,界面状态、更新事件处理与替换重启动作在 [app/update.rs](../apps/fadb-desktop/src/app/update.rs)。

### 5.1 触发时机

- 设置页“检查更新”可手动触发。
- 勾选「自动检查」时,启动约 5 秒后触发一次,之后运行期间每小时检查一次。
- 自动检查槽位与持久化时间戳无关;检查成功才会更新持久化的检查时间戳,失败仍会在下一个小时槽位重试。
- 正在检查、已发现新版本、正在下载或已有待安装文件时,自动检查不会重复发起请求。
- 正在下载或已有待安装文件时禁用检查按钮,避免新结果覆盖下载状态。

### 5.2 并发查询两个平台

当前写死的 API:

| 平台 | 最新正式版接口 |
| --- | --- |
| GitHub | `https://api.github.com/repos/yeqing17/fadb/releases/latest` |
| Gitee | `https://gitee.com/api/v5/repos/yeqing_17/fadb/releases/latest` |

`tokio::join!` 并发请求两端,每次检查总超时 10 秒,请求头为 `User-Agent: fadb/<当前版本>`。reqwest 遵循系统/环境代理设置。

- 一端失败:记录 warning,继续使用另一端的结果。
- 两端都失败:界面显示检查失败及两端错误详情。
- 两端都成功但没有更高版本:显示已是最新。

两端 `/releases/latest` 都跳过草稿和预发布版,因此预发布不会出现在稳定版客户端的更新提示里。

### 5.3 版本与资产判定

对每个来源分别执行 `evaluate_release`:

1. 标签去掉可能的 `v`/`V` 前缀,按 SemVer 解析;当前版本也解析。不可解析则忽略该来源。
2. 只有 `latest > running` 才产生候选;相等或更旧都视为无更新。
3. 在附件中寻找名称以 `x86_64-pc-windows-msvc.exe` 结尾的裸二进制,以及以 `SHA256SUMS.txt` 结尾的清单。Windows x64 构建启用了二进制匹配;其他目标没有该后缀。
4. 二进制与校验清单**两者都有**才得到可应用内下载的 `asset_url` 与 `checksum_url`;否则两者都置空,只保留 Release 页面链接。
5. Gitee API 缺少 GitHub 的 `html_url` 和附件大小时:页面链接按仓库与标签拼出;附件大小留空,下载时再用 HTTP `Content-Length` 显示进度。

### 5.4 两个来源如何选主与备用

把所有有效候选按以下优先级排序:

1. **版本号高者优先**,与来源无关。若 GitHub 已发新版本而 Gitee 仍是旧版本,走 GitHub;反之则走 Gitee。
2. 同一版本中,**有可校验应用内下载的一方**优先于只能打开网页的一方。
3. 仍是平局时,**Gitee 优先**,因为国内下载通常更稳定。

主候选确定后,只有**与主候选版本相同**且同时有二进制和校验清单的其他候选才会加入 `mirrors`。较低的旧版本不会成为备用。若某个平台只发布了网页链接,它也不会成为可下载镜像。

典型结果:

| GitHub | Gitee | 主来源及备用 |
| --- | --- | --- |
| v0.9.0,资产齐全 | v0.9.0,资产齐全 | 主 Gitee,备用 GitHub |
| v0.9.1,资产齐全 | v0.9.0,资产齐全 | 主 GitHub;Gitee 版本较旧,不作备用 |
| v0.9.0,只有网页链接 | v0.9.0,资产齐全 | 主 Gitee |
| v0.9.0,资产齐全 | v0.9.0,只有网页链接 | 主 GitHub |
| v0.9.1,只有网页链接 | v0.9.0,资产齐全 | 仍选更高版本 v0.9.1 但只能打开网页;不会降级到 v0.9.0 下载 |
| 请求失败 | v0.9.0,资产齐全 | 主 Gitee |

## 6. 下载、校验与替换

### 6.1 下载与回退

用户点击“下载”后,`update_download_locations` 生成有序列表:主源在前,同版本备用源在后。

- 对每个源发 GET 下载裸 exe。连接超时和读空闲超时各为 10 秒,**没有总时长超时**,慢速但持续有数据的大文件可以继续,用户可随时取消。
- 主源发生 HTTP 错误、网络中断、文件系统错误、清单缺失/不匹配等任何非取消失败时:删除临时文件、记录日志、清理进度并尝试下一个同版本镜像。切换镜像会从 0 重新下载并重新计算哈希。
- 用户取消立即结束,不再尝试备用源。
- 进度按约 100 ms 节流发送。总大小优先取下载响应的 `Content-Length`,否则用 GitHub API 给出的附件大小;两者都没有时进度条显示不确定动画。

### 6.2 文件与校验

临时文件都放在当前运行的 exe 同目录下:

- 下载中的 `<exe>.download`,例如 `fadb.exe.download`。
- 校验通过后改名成的待安装 `<exe>.new`,例如 `fadb.exe.new`。

下载过程中一边写 `.download`,一边更新 SHA256 计算器。响应体结束后才请求校验清单(避免长下载同时占着两条连接),从 `SHA256SUMS.txt` 按文件名找 64 位十六进制摘要,大小写不敏感,与刚计算的 SHA256 比对:

- 通过:把 `.download` 重命名为 `.new`,进入“下载完成,可重启”。
- 摘要缺失、格式不符或值不匹配:本次源失败,删除 `.download`,继续下一镜像或报下载失败。
- 用户取消或任一步失败:删除 `.download`;不会把半成品当作可安装更新。

同一套 Actions 产物让两个平台原本字节一致,但客户端不会因此跳过校验;从备用平台下载时会重新算摘要并用该平台的清单验证。

### 6.3 重启替换

`apply_pending_update` 的步骤:

1. 定位当前 exe 与 `.new`;`.new` 不存在则报错。
2. 删除可能残留的 `fadb.exe.old`,把正在运行的 exe 重命名为 `.old`。
3. 把 `.new` 重命名为正式 exe 名。失败时把 `.old` 改回原名并报错。
4. 启动新 exe。启动成功后旧进程退出;启动失败则把新文件退回 `.new`、旧文件改回原名,保留已下载的更新以便重试。

Windows 允许重命名正在运行的 exe,但不允许覆盖它,所以需要 `.old -> 新文件 -> 启动新进程 -> 旧进程退出` 的顺序。新版本启动时在 `main` 里删除上一个 `.old`。

注意:

- 更新是整包替换裸 exe,不是增量更新,也不会自动在后台下载或自动重启。
- 应用安装目录必须对当前用户可写,否则流式下载或重命名会失败并在界面/日志给出原因。
- SHA256 清单解决的是下载完整性与同一发布的一致性;它从同一组 HTTPS 发布渠道取得,并不等同于独立代码签名的信任链。
- 自动回退只覆盖“下载/校验失败”和“替换后立即启动失败”;若新版本已经启动但运行异常,当前没有自动回滚到 `.old` 的逻辑。

## 7. 仓库配置与维护注意事项

- 在 GitHub 仓库的 Actions Secrets 配置 `GITEE_TOKEN`。它需要能读写该仓库的发行版及附件。token 只应放在 Actions Secret 或当前进程的临时环境变量中。
- 工作流中 Gitee 的 owner/repo、目标分支以及 validate 的 GitHub `repository` 校验目前都是针对 `yeqing17/fadb` 与 `yeqing_17/fadb` 写死的常量。迁移仓库或做长期 fork 时要同步调整。
- 日常推送到 `master` 或发起 PR 跑的是 [ci.yml](../.github/workflows/ci.yml)(格式、Clippy、测试、release 构建),不会发布发行版;只有 `v*` 标签或手动运行 Release 才发布。
- Gitee 是 GitHub 构建产物的分发镜像,不是第二套独立构建。修复版本同步问题应修源头版本、标签和源码提交,再重传附件。
- 若 Gitee 上传中途失败,直接重跑脚本:它会复用已有 Release,删除同名的已上传附件并重新上传全部三个文件,清单最后落地。

## 8. 测试覆盖与发布记录

桌面端 `runtime/update.rs` 的更新单元测试不访问网络,使用构造的 GitHub/Gitee JSON,覆盖:

- 带或不带 `v` 前缀的更高版本可用;相等、更旧、不可解析标签保持安静。
- 两个来源同版本时优先 Gitee 并保留 GitHub 镜像;版本更高者优先,即使它不是偏好来源。
- GitHub 失败时 Gitee 单独可用。
- 同版本时有可校验下载的一方优先;无匹配二进制时只给网页;Gitee 缺少页面字段/大小时能补全并强制要求可校验二进制。
- 资产按后缀选择,校验清单按文件名与大小写不敏感查找。

发布侧在 v0.8.22/v0.8.23 实际验证了:GitHub Actions 的 validate、Windows build、GitHub Release 成功;脚本的本地摘要校验、Gitee 发行版创建、三个附件上传及服务端回读大小成功;两平台 latest 接口返回正确标签与资产。v0.8.23 相比 v0.8.22 只提升版本号,用于让已安装的 v0.8.22 可以实际走一遍“发现更新 -> 下载校验 -> 重启替换”的应用内流程;这一步属于手工端到端验证,不应由单元测试或 Release 成功来推断已经完成。
