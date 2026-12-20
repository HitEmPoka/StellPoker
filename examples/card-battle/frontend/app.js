const SUITS = ["Clubs", "Diamonds", "Hearts", "Spades"];
const RANKS = ["2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K", "A"];

function decodeCard(value) {
  const suit = Math.floor(value / 13);
  const rank = value % 13;
  return { suit, rank, label: `${RANKS[rank]} of ${SUITS[suit]} (#${value})` };
}

function drawTwoDistinctCards() {
  const first = Math.floor(Math.random() * 52);
  let second = Math.floor(Math.random() * 52);
  while (second === first) {
    second = Math.floor(Math.random() * 52);
  }
  return [first, second];
}

document.getElementById("battleBtn").addEventListener("click", () => {
  const contractId = document.getElementById("contractId").value.trim();
  const [c1Raw, c2Raw] = drawTwoDistinctCards();
  const c1 = decodeCard(c1Raw);
  const c2 = decodeCard(c2Raw);

  document.getElementById("p1Card").textContent = c1.label;
  document.getElementById("p2Card").textContent = c2.label;

  const p1Wins = c1.rank > c2.rank || (c1.rank === c2.rank && c1.suit > c2.suit);
  const winnerText = p1Wins ? "Player 1 wins" : "Player 2 wins";
  const targetNote = contractId
    ? `Ready to submit play(p1, ${c1Raw}, p2, ${c2Raw}) to ${contractId}`
    : "Enter a deployed contract ID above to target your testnet instance";

  document.getElementById("result").textContent = `${winnerText} — ${targetNote}.`;
});
