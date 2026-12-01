import { useState } from 'react';
import Image from 'next/legacy/image';

type FaqsProps = {
    question: string,
    response?: string,
}

const Faqs = ({ question, response }: FaqsProps) => {
    const [isToggled, setIsToggled] = useState<boolean>(false);

    return (
        <div className="h-auto w-auto my-6 bg-navy-light text-left rounded-lg hover:outline">
            <button type="button" className="flex w-full justify-between p-6 text-left" onClick={() => setIsToggled(!isToggled)}>
                <h4>{question}</h4>
                <span className={`transition-transform ${isToggled ? 'rotate-45' : ''}`}>
                    <Image src="/svg/button-plus.svg" height={30} width={30} />
                </span>
            </button>
            {isToggled && response && <p className="px-6 pb-6 text-white/80">{response}</p>}
        </div>
    );
};

export default Faqs;
