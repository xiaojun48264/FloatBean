# 浮豆工单管理

工单和规格存放在 [GitHub Issues](https://github.com/xiaojun48264/FloatBean/issues)。在仓库内使用 `gh`。首次写入前用 `gh repo view --json nameWithOwner` 核对目标为 `xiaojun48264/FloatBean`。目标不符时暂停写入。

## 读写工单

- 查询用 `gh issue list --state open`，可通过 `--label` 筛选。
- 读取用 `gh issue view <编号> --json number,title,body,labels,comments,author,createdAt,updatedAt,state`。
- 发布规格或任务用 `gh issue create --title "标题" --body-file "正文文件"`。
- 添加或移除标签用 `gh issue edit <编号> --add-label "标签"` 或 `--remove-label "标签"`。
- 关闭前先用 `gh issue comment <编号> --body "说明"` 记录原因，再用 `gh issue close <编号>` 关闭。

## 父子关系与阻塞

创建时用 `--parent` 指定父工单，用 `--blocked-by` 指定阻塞项。已有工单用 `gh issue edit <父编号> --add-sub-issue <子编号>` 或 `gh issue edit <子编号> --add-blocked-by <阻塞编号>`。

通过 `gh issue view <编号> --json blockedBy` 检查阻塞项。全部关闭才解除阻塞。原生关系不可用时，在正文顶部使用 `Part of #<父编号>` 或 `Blocked by: #<编号>`。

## Pull requests as a triage surface

**PRs as a request surface: no.**

外部 PR 默认不进入分诊队列。遇到单独的编号时，先用 `gh pr view <编号>` 判断是否为 PR，再按类型读取。
