"""Opt-in multi-account v3 development UI acceptance; never run before deployment.

Requires a disposable existing session with sharing enabled and two active test
accounts. Credentials come only from environment, never arguments or output:
V3_CHAT_OWNER_USER/PASSWORD and V3_CHAT_JOIN_USER/PASSWORD. Optional observer
V3_CHAT_OBSERVER_USER/PASSWORD verifies read-only access when configured.
Run on the development server with Selenium/Chromium in its approved environment.
No arbitrary browser JavaScript, token exports, provider calls, or production URLs.
"""
import argparse
import os
from pathlib import Path


def run(session_id, output):
    from selenium import webdriver
    from selenium.webdriver.common.by import By
    from selenium.webdriver.support.ui import WebDriverWait
    from selenium.webdriver.support import expected_conditions as EC
    origin = 'https://dev.webagent.live'
    drivers = []

    def browser():
        options = webdriver.ChromeOptions()
        options.add_argument('--headless=new')
        options.add_argument('--disable-dev-shm-usage')
        options.add_argument('--window-size=1280,900')
        driver = webdriver.Chrome(options=options)
        drivers.append(driver)
        return driver

    def wait(driver):
        return WebDriverWait(driver, 25)

    def visible(driver, selector):
        return wait(driver).until(EC.visibility_of_element_located((By.CSS_SELECTOR, selector)))

    def login(driver, prefix, route=None):
        if route:
            driver.get(origin + route)
            visible(driver, '[data-private-access-reveal]')
        reveal = wait(driver).until(EC.presence_of_element_located((By.CSS_SELECTOR, '[data-private-access-reveal]')))
        if reveal.is_displayed():
            reveal.click()
        user = visible(driver, '#login-username')
        user.send_keys(os.environ[prefix + '_USER'])
        driver.find_element(By.CSS_SELECTOR, '#login-password').send_keys(os.environ[prefix + '_PASSWORD'])
        driver.find_element(By.CSS_SELECTOR, '#login-submit').click()
        wait(driver).until(EC.staleness_of(user))

    def control(driver, name):
        return visible(driver, '[data-chat-control="' + name + '"]')

    def button(scope, label):
        return wait(scope).until(EC.element_to_be_clickable((By.XPATH, '//button[normalize-space(.)="' + label + '"]')))

    try:
        owner = browser()
        login(owner, 'V3_CHAT_OWNER', '/app?session_id=' + session_id)
        control(owner, 'share').click()
        panel = visible(owner, '[role="dialog"][aria-label="Share this chat"]')
        button(owner, 'Create link').click()
        link = visible(owner, 'input[aria-label="Link to this chat"]').get_attribute('value')
        panel.find_element(By.CSS_SELECTOR, 'button[aria-label="Close"]').click()
        wait(owner).until(EC.invisibility_of_element_located((By.CSS_SELECTOR, '.chat-people-panel')))
        assert control(owner, 'share').get_attribute('aria-expanded') == 'false'
        assert link.startswith(origin + '/app#/join/')

        # The link opens the join page signed out; signing in keeps the invitation.
        joined = browser()
        joined.get(link)
        visible(joined, '.join-card')
        assert link.rsplit('/', 1)[1] not in joined.current_url, 'the token stayed in the address'
        button(joined, 'Sign in').click()
        login(joined, 'V3_CHAT_JOIN')
        button(joined, 'Join chat').click()
        wait(joined).until(lambda d: 'session_id=' + session_id in d.current_url)
        sentinel = 'Shared chat browser acceptance: a message between people.'
        for driver in (joined, owner):
            wait(driver).until(EC.element_to_be_clickable((By.CSS_SELECTOR, '[data-chat-control="people"]'))).click()
            visible(driver, '[role="dialog"][aria-label="People"]')
        visible(joined, '.people-field').send_keys(sentinel)
        joined.find_element(By.CSS_SELECTOR, '.people-write .btn').click()
        for driver in (joined, owner):
            wait(driver).until(lambda d: sentinel in visible(d, '.people-messages').text)
        assert 'joined' in visible(owner, '.people-line').text
        owner.refresh()
        control(owner, 'people')
        assert 'session_id=' + session_id in owner.current_url
        assert sentinel not in visible(owner, '#chat-messages').text, 'the agent chat holds no message between people'

        if os.environ.get('V3_CHAT_OBSERVER_USER'):
            observer = browser()
            login(observer, 'V3_CHAT_OBSERVER', '/app?session_id=' + session_id)
            control(observer, 'people').click()
            visible(observer, '.people-list')
            assert not observer.find_element(By.CSS_SELECTOR, '.people-talk').is_displayed()
            assert not any(item.is_displayed() for item in observer.find_elements(By.CSS_SELECTOR, '[data-chat-control="share"]'))

        output.mkdir(parents=True, exist_ok=True)
        owner.save_screenshot(str(output / 'shared-chat-desktop.png'))
        joined.set_window_size(390, 844)
        joined.refresh()
        wait(joined).until(lambda d: control(d, 'people').is_displayed())
        joined.save_screenshot(str(output / 'shared-chat-mobile.png'))
        print('PASS: invitation link, join page, People messages, reload, and mobile controls')
    finally:
        for driver in drivers:
            driver.quit()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--session-id', required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    run(args.session_id, args.output)
