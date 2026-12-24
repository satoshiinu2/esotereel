use tap::Tap;

pub trait ParseableAtom {
    type AssetFacts;
    fn parse_atom(word: &str, source: &str) -> anyhow::Result<Self>;
    fn matches(&self, facts: &Self::AssetFacts) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node<A: ParseableAtom> {
    Atom(A),
    Not(Box<Node<A>>),
    And(Box<Node<A>>, Box<Node<A>>),
    Or(Box<Node<A>>, Box<Node<A>>),
}

impl<A: ParseableAtom> Node<A> {
    fn evaluate(&self, facts: &A::AssetFacts) -> Option<Vec<A>> {
        match self {
            Node::Atom(atom) => atom.matches(facts).then(|| vec![*atom]),
            // NOT は当たった原子を残さない（理由表示は正の一致だけ）。
            Node::Not(inner) => inner.evaluate(facts).is_none().then(|| vec![]),
            Node::And(left, right) => {
                let left_match = left.evaluate(facts)?;
                let right_match = right.evaluate(facts)?;
                Some(left_match.tap_mut(|l| l.extend(right_match)))
            }
            Node::Or(left, right) => match (left.evaluate(facts), right.evaluate(facts)) {
                (Some(left_match), Some(right_match)) => {
                    Some(left_match.tap_mut(|l| l.extend(right_match)))
                }
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token<A: ParseableAtom> {
    Atom(A),
    And,
    Or,
    Not,
    OpenParen,
    CloseParen,
}

pub fn parse_expr<A: ParseableAtom>(source: &str) -> anyhow::Result<Node<A>> {
    let tokens = tokenize(source)?;
    let mut parser = Parser::<'_, A> {
        source,
        tokens: &tokens,
        position: 0,
    };
    let node = parser.parse_or()?;
    if parser.position != tokens.len() {
        anyhow::bail!("unexpected trailing input in from_asset expression `{source}`");
    }
    Ok(node)
}

fn tokenize(source: &str) -> anyhow::Result<Vec<Token<A>>> {
    let mut tokens = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(&ch) = chars.peek() {
        match ch {
            ch if ch.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                tokens.push(Token::OpenParen);
            }
            ')' => {
                chars.next();
                tokens.push(Token::CloseParen);
            }
            _ => {
                let mut word = String::new();
                while let Some(&ch) = chars.peek() {
                    if ch.is_whitespace() || ch == '(' || ch == ')' {
                        break;
                    }
                    word.push(ch);
                    chars.next();
                }
                tokens.push(parse_word(&word, source)?);
            }
        }
    }
    if tokens.is_empty() {
        anyhow::bail!("empty from_asset expression");
    }
    Ok(tokens)
}

fn parse_word(word: &str, source: &str) -> anyhow::Result<Token<A>> {
    if word.eq_ignore_ascii_case("and") {
        return Ok(Token::And);
    }
    if word.eq_ignore_ascii_case("or") {
        return Ok(Token::Or);
    }
    if word.eq_ignore_ascii_case("not") {
        return Ok(Token::Not);
    }
    Ok(Token::Atom(A::parse_atom(word, source)?))
}

struct Parser<'a, A: ParseableAtom> {
    source: &'a str,
    tokens: &'a [Token<A>],
    position: usize,
}

impl<A: ParseableAtom> Parser<'_, A> {
    fn peek(&self) -> Option<&Token<A>> {
        self.tokens.get(self.position)
    }

    fn parse_or(&mut self) -> anyhow::Result<Node<A>> {
        let mut node = self.parse_and()?;
        while self.peek() == Some(&Token::Or) {
            self.position += 1;
            let right = self.parse_and()?;
            node = Node::Or(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> anyhow::Result<Node<A>> {
        let mut node = self.parse_unary()?;
        while self.peek() == Some(&Token::And) {
            self.position += 1;
            let right = self.parse_unary()?;
            node = Node::And(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_unary(&mut self) -> anyhow::Result<Node<A>> {
        match self.peek() {
            Some(Token::Not) => {
                self.position += 1;
                Ok(Node::Not(Box::new(self.parse_unary()?)))
            }
            Some(Token::OpenParen) => {
                self.position += 1;
                let node = self.parse_or()?;
                if self.peek() != Some(&Token::CloseParen) {
                    anyhow::bail!(
                        "missing closing parenthesis in from_asset expression `{}`",
                        self.source
                    );
                }
                self.position += 1;
                Ok(node)
            }
            Some(Token::Atom(atom)) => {
                self.position += 1;
                Ok(Node::Atom(*atom))
            }
            _ => anyhow::bail!(
                "expected an atom, NOT or `(` in from_asset expression `{}`",
                self.source
            ),
        }
    }
}
