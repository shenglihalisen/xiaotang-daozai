//! 等用户决定的审批请求，按会话排队：岛上每个会话同时只显示一张卡片，
//! 前一张关掉之后才轮到同一会话的下一个请求。每个请求的连接线程就在这里等用户的选择。

use serde_json::Value;

use super::decision::{Activity, Agent, Answers, Decision, HookInput, Kind, Settled};

/// 一张卡片要显示的请求。
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalRequest {
    pub id: u64,
    pub agent: Agent,
    /// 一次审批，或一个问题（Claude Code 的 AskUserQuestion，内容是 `tool_input.questions`）。
    pub kind: Kind,
    pub session_id: String,
    pub cwd: Option<String>,
    pub tool_name: String,
    pub tool_input: Value,
    pub permission_suggestions: Option<Value>,
    /// Unix 毫秒。
    pub received_at: i64,
    /// 插件自己给的一句话摘要，有就优先显示（DSH 才有）。
    pub summary: Option<String>,
    /// 发问的子 agent；主 agent 为 None。不显示，只用于匹配。
    pub(crate) agent_id: Option<String>,
}

/// 卡片为什么消失。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// 在岛上允许、拒绝或回答了。
    Decided,
    /// 等过了时限：交回终端。
    Timeout,
    /// agent 主动断开（终端里按了 Esc，或者它退出了）。
    Disconnected,
    /// 在岛上点了「去终端处理」。
    HandedBack,
    /// 岛仔退出：交回终端。
    Shutdown,
    /// 会话在岛上没有参与的情况下走下去了（用户在终端里答了）。
    AnsweredElsewhere,
}

/// 用户的回答，等请求线程来取。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub decision: Decision,
    pub message: Option<String>,
    /// 给 `Decision::Answer` 用。
    pub answers: Option<Answers>,
}

struct Entry {
    request: ApprovalRequest,
    outcome: Option<Outcome>,
    /// 在岛上没有参与的情况下被回答；请求线程负责把卡片收掉。
    elsewhere: bool,
}

#[derive(Default)]
pub(crate) struct Queue {
    entries: Vec<Entry>,
    last_id: u64,
    shutting_down: bool,
}

impl Queue {
    /// 入队。返回这个请求，以及它是不是本会话的第一个（现在就要显示）。
    pub fn push(
        &mut self,
        agent: Agent,
        kind: Kind,
        input: HookInput,
        received_at: i64,
    ) -> (ApprovalRequest, bool) {
        self.last_id += 1;
        let request = ApprovalRequest {
            id: self.last_id,
            agent,
            kind,
            session_id: input.session_id,
            cwd: input.cwd,
            tool_name: input.tool_name,
            tool_input: input.tool_input,
            permission_suggestions: input.permission_suggestions,
            received_at,
            summary: input.summary,
            agent_id: input.agent_id,
        };
        let shown = !self
            .entries
            .iter()
            .any(|entry| same_session(&entry.request, &request));
        self.entries.push(Entry { request: request.clone(), outcome: None, elsewhere: false });
        (request, shown)
    }

    /// `agent` 的会话做了 `activity`，所以它等的东西已经在别处被回答。
    /// 一轮结束会把该 agent 的请求全部结掉；一个工具调用则精确匹配同一次调用，
    /// 没有完全一样的输入时，只有在同类工具只有一个请求的情况下才结掉它。
    /// 返回这次结掉的 id；岛仔会用 `{}` 回答它们，而 agent 已经不再读了。
    pub fn settle_elsewhere(&mut self, agent: Agent, activity: &Activity) -> Vec<u64> {
        let open = |entry: &&mut Entry| {
            let request = &entry.request;
            entry.outcome.is_none()
                && !entry.elsewhere
                && request.agent == agent
                && request.session_id == activity.session_id
                && request.agent_id == activity.agent_id
        };
        let mut settled: Vec<u64> = Vec::new();
        match &activity.settled {
            Settled::Turn => {
                for entry in self.entries.iter_mut().filter(|entry| open(entry)) {
                    entry.elsewhere = true;
                    settled.push(entry.request.id);
                }
            }
            Settled::ToolCall { tool_name, tool_input } => {
                let same_tool: Vec<&mut Entry> = self
                    .entries
                    .iter_mut()
                    .filter(|entry| open(entry) && entry.request.tool_name == *tool_name)
                    .collect();
                let exact = same_tool
                    .iter()
                    .position(|entry| entry.request.tool_input == *tool_input);
                let index = exact.or((same_tool.len() == 1).then_some(0));
                if let Some(entry) = index.and_then(|index| same_tool.into_iter().nth(index)) {
                    entry.elsewhere = true;
                    settled.push(entry.request.id);
                }
            }
        }
        settled
    }

    /// `id` 是不是已经在岛上没有参与的情况下被回答了。
    pub fn answered_elsewhere(&self, id: u64) -> bool {
        self.entries.iter().any(|entry| entry.request.id == id && entry.elsewhere)
    }

    /// 记下用户对一个正在显示的请求的选择。
    pub fn decide(&mut self, id: u64, outcome: Outcome) -> Result<(), String> {
        let shown = self.shown_ids();
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.request.id == id)
            .ok_or_else(|| "这个审批已经结束了。".to_string())?;
        if !shown.contains(&id) {
            return Err("这个审批还排在别的请求后面。".to_string());
        }
        if !outcome.decision.fits(entry.request.kind) {
            return Err("这个请求不接受这个选择。".to_string());
        }
        if outcome.decision == Decision::Answer
            && outcome.answers.as_ref().is_none_or(Answers::is_empty)
        {
            return Err("回答至少要给一个答案。".to_string());
        }
        entry.outcome.get_or_insert(outcome);
        Ok(())
    }

    /// `id` 已经被选了什么，如果有的话。
    pub fn outcome(&self, id: u64) -> Option<Outcome> {
        self.entries
            .iter()
            .find(|entry| entry.request.id == id)?
            .outcome
            .clone()
    }

    /// 把一个请求拿出来。返回它同一会话的下一个请求，那个现在要显示。
    pub fn remove(&mut self, id: u64) -> Option<ApprovalRequest> {
        let index = self.entries.iter().position(|entry| entry.request.id == id)?;
        let removed = self.entries.remove(index).request;
        let was_shown = !self.entries[..index]
            .iter()
            .any(|entry| same_session(&entry.request, &removed));
        if !was_shown {
            return None;
        }
        self.entries
            .iter()
            .find(|entry| same_session(&entry.request, &removed))
            .map(|entry| entry.request.clone())
    }

    /// 现在要显示的请求：每个会话的第一个，最早的在前面。
    pub fn shown(&self) -> Vec<ApprovalRequest> {
        let ids = self.shown_ids();
        self.entries
            .iter()
            .filter(|entry| ids.contains(&entry.request.id))
            .map(|entry| entry.request.clone())
            .collect()
    }

    fn shown_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if !self.entries[..index]
                .iter()
                .any(|before| same_session(&before.request, &entry.request))
            {
                ids.push(entry.request.id);
            }
        }
        ids
    }

    /// 从现在起每个等待中的请求都交回终端，新来的立刻交回。
    pub fn shut_down(&mut self) {
        self.shutting_down = true;
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

fn same_session(a: &ApprovalRequest, b: &ApprovalRequest) -> bool {
    a.agent == b.agent && a.session_id == b.session_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(session: &str, tool: &str, command: &str) -> HookInput {
        HookInput {
            session_id: session.into(),
            cwd: None,
            tool_name: tool.into(),
            tool_input: json!({ "command": command }),
            permission_suggestions: None,
            agent_id: None,
            summary: None,
        }
    }

    fn outcome(decision: Decision) -> Outcome {
        Outcome { decision, message: None, answers: None }
    }

    #[test]
    fn one_card_per_session_and_the_next_waits_its_turn() {
        let mut queue = Queue::default();
        let (first, shown) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "ls"), 1);
        assert!(shown);
        let (second, shown) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "pwd"), 2);
        assert!(!shown, "同一会话的第二个请求排在后面");
        assert_eq!(queue.shown().len(), 1);
        // 排队中的请求还不能被决定。
        assert!(queue.decide(second.id, outcome(Decision::Allow)).is_err());

        assert_eq!(queue.remove(first.id), Some(second.clone()), "前一个走掉后下一个顶上来");
        assert_eq!(queue.shown().len(), 1);
        assert!(queue.decide(second.id, outcome(Decision::Allow)).is_ok());
    }

    #[test]
    fn different_sessions_show_at_once() {
        let mut queue = Queue::default();
        queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "ls"), 1);
        queue.push(Agent::Codex, Kind::Permission, input("s1", "Bash", "ls"), 2);
        assert_eq!(queue.shown().len(), 2, "不同 agent 的同一会话 id 也算两个会话");
    }

    #[test]
    fn a_question_takes_answers_and_an_approval_does_not() {
        let mut queue = Queue::default();
        let (question, _) = queue.push(Agent::ClaudeCode, Kind::Question, input("s1", "AskUserQuestion", ""), 1);
        assert!(queue.decide(question.id, outcome(Decision::Allow)).is_err());
        let mut answers = Answers::new();
        answers.insert("问".into(), "答".into());
        let answer = Outcome { decision: Decision::Answer, message: None, answers: Some(answers) };
        assert!(queue.decide(question.id, answer).is_ok());
    }

    #[test]
    fn an_end_of_turn_settles_everything_waiting() {
        let mut queue = Queue::default();
        let (a, _) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "ls"), 1);
        let (b, _) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Edit", "x"), 2);
        queue.push(Agent::ClaudeCode, Kind::Permission, input("s2", "Bash", "ls"), 3);
        let activity = Activity { session_id: "s1".into(), agent_id: None, settled: Settled::Turn };
        let settled = queue.settle_elsewhere(Agent::ClaudeCode, &activity);
        assert_eq!(settled.len(), 2, "同一会话的都结掉");
        assert!(queue.answered_elsewhere(a.id) && queue.answered_elsewhere(b.id));
    }

    #[test]
    fn a_tool_call_settles_the_request_with_the_same_input() {
        let mut queue = Queue::default();
        let (first, _) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "ls"), 1);
        let (second, _) = queue.push(Agent::ClaudeCode, Kind::Permission, input("s1", "Bash", "pwd"), 2);
        let activity = Activity {
            session_id: "s1".into(),
            agent_id: None,
            settled: Settled::ToolCall { tool_name: "Bash".into(), tool_input: json!({ "command": "pwd" }) },
        };
        assert_eq!(queue.settle_elsewhere(Agent::ClaudeCode, &activity), vec![second.id]);
        assert!(!queue.answered_elsewhere(first.id));
    }

    #[test]
    fn a_subagent_request_is_not_settled_by_its_parent() {
        let mut queue = Queue::default();
        let mut child = input("s1", "Bash", "ls");
        child.agent_id = Some("sub".into());
        let (request, _) = queue.push(Agent::ClaudeCode, Kind::Permission, child, 1);
        let activity = Activity { session_id: "s1".into(), agent_id: None, settled: Settled::Turn };
        assert!(queue.settle_elsewhere(Agent::ClaudeCode, &activity).is_empty());
        assert!(!queue.answered_elsewhere(request.id));
    }

    #[test]
    fn shutting_down_stops_new_requests_showing() {
        let mut queue = Queue::default();
        queue.shut_down();
        assert!(queue.is_shutting_down());
    }
}
