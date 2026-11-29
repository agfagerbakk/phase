/**
 * The game-over screen can be collapsed so the final board stays reviewable:
 * the full-screen results overlay otherwise covers the game menu (log toggle,
 * Help → Export Replay) and the game log panel for good.
 *
 * `MotionGlobalConfig.skipAnimations` is the `GamePage.commanderTeardown` recipe:
 * the result buttons are gated on the title spring's `onAnimationComplete`,
 * which never settles under happy-dom's rAF.
 */
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { MemoryRouter } from "react-router";
import { MotionGlobalConfig } from "framer-motion";

import { GameOverScreen } from "../GamePage";
import { gameStateFactory } from "../../test/factories/gameStateFactory";
import { setGameStoreForTest } from "../../test/helpers/gameStoreHelpers";
import { useGameStore } from "../../stores/gameStore";

function renderGameOver({ isOnlineMode = false }: { isOnlineMode?: boolean } = {}) {
  const gameState = gameStateFactory.withPlayers(0, 1).gameOver(0).build();
  setGameStoreForTest({ gameState });
  return render(
    <MemoryRouter initialEntries={["/game/test-game?mode=ai"]}>
      <GameOverScreen
        winner={0}
        mode={isOnlineMode ? "online" : "ai"}
        seatMode="ai"
        isOnlineMode={isOnlineMode}
      />
    </MemoryRouter>,
  );
}

describe("GameOverScreen — reviewing the board after the game", () => {
  beforeEach(() => {
    MotionGlobalConfig.skipAnimations = true;
  });

  afterEach(() => {
    MotionGlobalConfig.skipAnimations = false;
    cleanup();
    useGameStore.getState().reset();
  });

  it("collapses the results overlay into a banner that keeps the outcome", async () => {
    renderGameOver();

    await userEvent.click(await screen.findByRole("button", { name: "View Board" }));

    const banner = screen.getByRole("region", { name: "Game over: reviewing the board" });
    expect(banner).toHaveTextContent("VICTORY");
    // The full-screen overlay and its exits are gone while reviewing.
    expect(screen.queryByRole("button", { name: "Rematch" })).toBeNull();
    expect(screen.queryByRole("button", { name: "View Board" })).toBeNull();
    // The pressed button unmounted, so focus moves to its counterpart.
    expect(screen.getByRole("button", { name: "Show Results" })).toHaveFocus();
  });

  it("restores the results overlay and its exits from the banner", async () => {
    renderGameOver();

    await userEvent.click(await screen.findByRole("button", { name: "View Board" }));
    await userEvent.click(screen.getByRole("button", { name: "Show Results" }));

    expect(await screen.findByRole("button", { name: "Rematch" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Return to Menu" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Game over: reviewing the board" })).toBeNull();
    expect(screen.getByRole("button", { name: "View Board" })).toHaveFocus();
  });

  it("offers board review alongside the online exit too", async () => {
    renderGameOver({ isOnlineMode: true });

    expect(await screen.findByRole("button", { name: "Back to Lobby" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "View Board" })).toBeInTheDocument();
  });

  it("does not move focus on first render", async () => {
    renderGameOver();

    const viewBoard = await screen.findByRole("button", { name: "View Board" });
    expect(viewBoard).not.toHaveFocus();
  });
});
